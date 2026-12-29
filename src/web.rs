use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, COOKIE, ETAG, HOST,
    IF_NONE_MATCH, ORIGIN, RANGE, SET_COOKIE,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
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

use crate::embedded_fonts;
use crate::engine::codecs::{
    list_archive, preview_entry, resolve_vault_password_for_archive, verify_archive_password,
    VaultMatch,
};
use crate::engine::entropy::{detect_format, format_catalog, ArchiveFormat, ALL_ASSOCIATED_EXTENSIONS, RECOMMENDED_EXTENSIONS};
use crate::engine::jobs::JobManager;
use crate::engine::scheduler::ResourceProfile;
use crate::engine::tools::{analyze_archive, compare_archives, compute_hashes, run_live_benchmark, scan_archive_defender, search_archive_content};
use crate::engine::vrun::{RamStreamCache, VirtualRunManager};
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
const UI_UNIFORM_GRID_JS: &str = include_str!("../ui/storm_uniform_icon_grid.js");
const UI_CHARTS_JS: &str = include_str!("../ui/charts.js");
const UI_GUIDE_JS: &str = include_str!("../ui/guide.js");
const UI_APP_JS: &str = include_str!("../ui/app.js");
const ICON_PNG_BYTES: &[u8] = include_bytes!("../assets/icon_128.png");

const INDEX_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; frame-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none';";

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
    pub unlocked_passwords: Arc<Mutex<HashMap<PathBuf, VaultMatch>>>,
    pub vrun: Arc<VirtualRunManager>,
    pub stream_cache: Arc<RamStreamCache>,
    pub headless: bool,
    pub bound_port: Arc<AtomicU16>,
}

fn vault_entry_json(v: &VaultEntry) -> Value {
    json!({
        "id": v.id,
        "label": v.label,
        "sites": v.sites,
        "auto_apply": v.auto_apply,
        "use_count": v.use_count,
        "last_used_at": v.last_used_at,
        "created_at": v.created_at,
    })
}

fn cache_unlocked_password(state: &AppState, path: &Path, matched: &VaultMatch) {
    if let Ok(mut g) = state.unlocked_passwords.lock() {
        g.insert(path.to_path_buf(), matched.clone());
        if let Ok(canon) = fs::canonicalize(path) {
            g.insert(canon, matched.clone());
        }
    }
}

fn lookup_cached_password(state: &AppState, path: &Path) -> Option<VaultMatch> {
    let g = state.unlocked_passwords.lock().ok()?;
    if let Some(m) = g.get(path) {
        return Some(m.clone());
    }
    if let Ok(canon) = fs::canonicalize(path) {
        if let Some(m) = g.get(&canon) {
            return Some(m.clone());
        }
    }
    None
}

fn record_vault_use(state: &AppState, vault_id: &str) {
    if let Ok(mut s) = state.settings.lock() {
        if let Some(entry) = s.password_vault.iter_mut().find(|v| v.id == vault_id) {
            entry.use_count = entry.use_count.saturating_add(1);
            entry.last_used_at = chrono::Utc::now().to_rfc3339();
            let _ = storage::save_settings(&s);
        }
    }
}

fn auto_resolve_and_record_password(state: &AppState, path: &Path, explicit_pw: &str) -> (String, Option<VaultMatch>) {
    if !explicit_pw.is_empty() {
        return (explicit_pw.to_string(), None);
    }
    if let Some(cached) = lookup_cached_password(state, path) {
        return (cached.password.clone(), Some(cached));
    }
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    if let Some(matched) = resolve_vault_password_for_archive(path, &settings) {
        cache_unlocked_password(state, path, &matched);
        record_vault_use(state, &matched.id);
        return (matched.password.clone(), Some(matched));
    }
    (String::new(), None)
}

pub fn generate_token() -> String {
    let mut b = [0u8; 24];
    rand::rng().fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_localhost_host_header(val: &str, expected_port: u16) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.contains('@') || trimmed.contains('/') || trimmed.contains('\\') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        if addr != "::1" {
            return false;
        }
        if after.is_empty() {
            return expected_port == 0;
        }
        let Some(port_str) = after.strip_prefix(':') else {
            return false;
        };
        let Ok(p) = port_str.parse::<u16>() else {
            return false;
        };
        return expected_port == 0 || p == expected_port;
    }
    let mut parts = lower.split(':');
    let host = parts.next().unwrap_or("");
    let port_opt = parts.next();
    if parts.next().is_some() {
        return false;
    }
    if !matches!(host, "127.0.0.1" | "localhost") {
        return false;
    }
    match port_opt {
        Some(port_str) => {
            let Ok(p) = port_str.parse::<u16>() else {
                return false;
            };
            expected_port == 0 || p == expected_port
        }
        None => expected_port == 0,
    }
}

fn is_localhost_origin_header(val: &str, expected_port: u16) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.contains('@') {
        return false;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if !matches!(lower.as_str(), "127.0.0.1" | "localhost" | "[::1]" | "::1") {
        return false;
    }
    if expected_port > 0 {
        return parsed.port_or_known_default() == Some(expected_port);
    }
    true
}

fn is_static_ui_path(path: &str) -> bool {
    path == "/"
        || path == "/icon.png"
        || path == "/favicon.ico"
        || path.starts_with("/ui/")
        || path.starts_with("/assets/")
        || path.starts_with("/fonts/")
}

fn is_headless_readonly_route(path: &str) -> bool {
    is_static_ui_path(path)
        || matches!(
            path,
            "/api/bootstrap"
                | "/api/events"
                | "/api/drives"
                | "/api/fs"
                | "/api/fs/list"
                | "/api/formats"
                | "/api/telemetry"
                | "/api/vrun/sessions"
        )
}

fn has_valid_header_token(req: &Request, expected: &str) -> bool {
    req.headers()
        .get("x-storm-token")
        .and_then(|v| v.to_str().ok())
        .map(|h| constant_time_eq(h, expected))
        .unwrap_or(false)
}

fn check_auth(req: &Request, state: &AppState) -> bool {
    let expected_port = state.bound_port.load(Ordering::SeqCst);
    let Some(host) = req.headers().get(HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if !is_localhost_host_header(host, expected_port) {
        return false;
    }
    if let Some(origin) = req.headers().get(ORIGIN).and_then(|v| v.to_str().ok()) {
        if !is_localhost_origin_header(origin, expected_port) {
            return false;
        }
    }

    let path = req.uri().path();
    let method = req.method();
    if method == Method::GET && is_static_ui_path(path) {
        return true;
    }

    if state.headless {
        if method == Method::GET && is_headless_readonly_route(path) {
            return true;
        }
        return has_valid_header_token(req, &state.token);
    }

    if has_valid_header_token(req, &state.token) {
        return true;
    }

    // Cookie auth and query token auth are restricted strictly to read-only GET endpoints
    if method == Method::GET {
        if let Some(c) = req.headers().get(COOKIE).and_then(|v| v.to_str().ok()) {
            for part in c.split(';') {
                let p = part.trim();
                if let Some(val) = p.strip_prefix("storm_arc_tok=") {
                    if constant_time_eq(val, &state.token) {
                        return true;
                    }
                }
            }
        }
        if matches!(path, "/api/events" | "/api/archive/stream") {
            if let Some(q) = req.uri().query() {
                for pair in q.split('&') {
                    if let Some(val) = pair.strip_prefix("token=") {
                        if constant_time_eq(val, &state.token) {
                            return true;
                        }
                    }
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
            .header(CACHE_CONTROL, "no-store")
            .body(Body::from(bytes))
            .unwrap();
    }
    (StatusCode::NOT_FOUND, "Not found").into_response()
}

async fn api_font_file(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    let safe = name.replace("..", "").replace(['/', '\\'], "");
    if let Some(bytes) = embedded_fonts::get_font(&format!("/fonts/{safe}")) {
        return Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "font/woff2")
            .header(CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(Body::from(bytes))
            .unwrap();
    }
    (StatusCode::NOT_FOUND, "Not found").into_response()
}

async fn api_bootstrap(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let (cpu_pct, ram_mb) = state.jobs.sample_sys();
    let jobs_snap = state.jobs.snapshot();
    let vrun_snap = state.vrun.list_sessions();
    let upd_snap = state.last_update.lock().ok().and_then(|u| u.clone());
    let has_hdr_token = headers
        .get("x-storm-token")
        .and_then(|v| v.to_str().ok())
        .map(|h| constant_time_eq(h, &state.token))
        .unwrap_or(false);
    let token = if !state.headless || has_hdr_token {
        state.token.clone()
    } else {
        String::new()
    };

    let (sys_info, drives) = tokio::task::spawn_blocking(move || {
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
        (sys_info, list_drives())
    })
    .await
    .unwrap_or_else(|_| {
        (
            SystemInfo {
                version: env!("CARGO_PKG_VERSION").to_string(),
                cpu_brand: "x64 CPU".to_string(),
                logical_cores: 4,
                physical_cores: 2,
                total_ram_mb: 0,
                portable: storage::is_portable(),
                data_dir: storage::data_dir().to_string_lossy().to_string(),
                exe_path: String::new(),
                detected_winrar: None,
                detected_7zip: None,
                os_language: "en".to_string(),
                formats_count: ALL_ASSOCIATED_EXTENSIONS.len(),
                extra: std::collections::HashMap::new(),
            },
            vec!["C:\\".to_string()],
        )
    });

    let mut s_pub = settings;
    // Strip DPAPI ciphertexts from browser payload
    for v in s_pub.password_vault.iter_mut() {
        v.secret_b64 = "***".to_string();
    }
    Json(json!({
        "token": token,
        "settings": s_pub,
        "system": sys_info,
        "all_extensions": ALL_ASSOCIATED_EXTENSIONS,
        "recommended_extensions": RECOMMENDED_EXTENSIONS,
        "format_catalog": format_catalog(),
        "telemetry": { "cpu_pct": cpu_pct, "ram_mb": ram_mb },
        "jobs": jobs_snap,
        "vrun_sessions": vrun_snap,
        "drives": drives,
        "update": upd_snap,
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
    let path_q = q.path.clone();
    let payload = tokio::task::spawn_blocking(move || {
        let dir = if path_q.trim().is_empty() {
            std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("C:\\"))
        } else {
            PathBuf::from(&path_q)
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
        json!({
            "path": dir.to_string_lossy().to_string(),
            "parent": parent,
            "entries": entries,
        })
    })
    .await
    .unwrap_or_else(|_| json!({ "path": "", "parent": "", "entries": [] }));
    Json(payload)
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
    let st_bg = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let origin_domains = crate::engine::security::read_archive_source_sites(&p).domains;
        let first_try = list_archive(&p, enc.as_deref(), &pw);
        let mut info = match first_try {
            Ok(i) => i,
            Err(e) => {
                if pw.is_empty() {
                    let (auto_pw, matched) = auto_resolve_and_record_password(&st_bg, &p, "");
                    if let Some(m) = matched {
                        let mut i = list_archive(&p, enc.as_deref(), &auto_pw)?;
                        i.auto_unlocked_label = m.label;
                        i.auto_unlocked_site = m.matched_site.unwrap_or_default();
                        if i.detected_source_sites.is_empty() {
                            i.detected_source_sites = origin_domains;
                        }
                        return Ok::<_, anyhow::Error>(i);
                    }
                }
                return Err(e);
            }
        };
        if info.detected_source_sites.is_empty() {
            info.detected_source_sites = origin_domains;
        }
        if pw.is_empty() && info.is_encrypted {
            let (_auto_pw, matched) = auto_resolve_and_record_password(&st_bg, &p, "");
            if let Some(m) = matched {
                info.auto_unlocked_label = m.label;
                info.auto_unlocked_site = m.matched_site.unwrap_or_default();
            }
        }
        Ok(info)
    }).await;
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

async fn api_archive_preview(State(state): State<AppState>, Json(req): Json<PreviewReq>) -> impl IntoResponse {
    let p = PathBuf::from(&req.archive_path);
    let enc = if req.encoding.is_empty() || req.encoding == "auto" { None } else { Some(req.encoding) };
    let res = tokio::task::spawn_blocking(move || {
        let (pw, _) = auto_resolve_and_record_password(&state, &p, &req.password);
        preview_entry(&p, &req.entry_path, &pw, enc.as_deref())
    })
    .await;
    match res {
        Ok(Ok(payload)) => (StatusCode::OK, Json(json!(payload))),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

#[derive(Deserialize)]
struct StreamQuery {
    archive: String,
    entry: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    encoding: String,
}

const STREAM_SANDBOX_CSP: &str = "default-src 'none'; sandbox; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline';";

fn zero_copy_arc_body(data: Arc<Vec<u8>>, start: usize, end_exclusive: usize) -> Body {
    const CHUNK: usize = 256 * 1024;
    let stream = futures_util::stream::unfold((data, start, end_exclusive), |(buf, pos, end)| async move {
        if pos >= end {
            return None;
        }
        let next = (pos + CHUNK).min(end);
        let chunk = axum::body::Bytes::copy_from_slice(&buf[pos..next]);
        Some((Ok::<_, Infallible>(chunk), (buf, next, end)))
    });
    Body::from_stream(stream)
}

/// Zero-disk pure-RAM archive entry streamer with HTTP 206 Partial Content Range seeking,
/// ETag caching, strict sandbox CSP (anti-Stored-XSS), and bounded 256 KB streaming chunks.
async fn api_archive_stream(
    State(state): State<AppState>,
    Query(q): Query<StreamQuery>,
    headers: axum::http::HeaderMap,
) -> Response {
    let p = PathBuf::from(&q.archive);
    let enc = if q.encoding.is_empty() || q.encoding == "auto" { None } else { Some(q.encoding.clone()) };
    let st_bg = state.clone();
    let entry_q = q.entry.clone();
    let pw_q = q.password.clone();
    let range_hdr = headers.get(RANGE).and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    let inm_hdr = headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok()).map(|s| s.to_string());

    let loaded = tokio::task::spawn_blocking(move || {
        let (pw, _) = auto_resolve_and_record_password(&st_bg, &p, &pw_q);
        st_bg.stream_cache.get_or_load(&p, &entry_q, &pw, enc.as_deref())
    })
    .await;

    let cached = match loaded {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    let safe_mime = HeaderValue::from_str(&cached.mime)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let safe_etag = HeaderValue::from_str(&cached.etag)
        .unwrap_or_else(|_| HeaderValue::from_static("\"0\""));

    if let Some(inm) = inm_hdr {
        if inm.trim() == cached.etag && range_hdr.is_none() {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(ETAG, safe_etag)
                .header("Content-Security-Policy", STREAM_SANDBOX_CSP)
                .header("X-Content-Type-Options", "nosniff")
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    }

    let total = cached.bytes.len();
    if let Some(rh) = range_hdr {
        if let Some(spec) = rh.strip_prefix("bytes=") {
            let first = spec.split(',').next().unwrap_or("");
            let mut parts = first.split('-');
            let s_str = parts.next().unwrap_or("").trim();
            let e_str = parts.next().unwrap_or("").trim();
            let parsed = if s_str.is_empty() {
                e_str.parse::<usize>().ok().filter(|&n| n > 0).map(|suffix| {
                    (total.saturating_sub(suffix), total.saturating_sub(1))
                })
            } else {
                s_str.parse::<usize>().ok().and_then(|s| {
                    if e_str.is_empty() {
                        Some((s, total.saturating_sub(1)))
                    } else {
                        e_str.parse::<usize>().ok().map(|e| (s, e.min(total.saturating_sub(1))))
                    }
                })
            };
            match parsed {
                Some((start, end)) if total > 0 && start <= end && start < total => {
                    let len = end - start + 1;
                    return Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(CONTENT_TYPE, safe_mime)
                        .header(ACCEPT_RANGES, "bytes")
                        .header(CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
                        .header(CONTENT_LENGTH, len.to_string())
                        .header(ETAG, safe_etag)
                        .header("Content-Security-Policy", STREAM_SANDBOX_CSP)
                        .header("X-Content-Type-Options", "nosniff")
                        .header(CACHE_CONTROL, "no-store")
                        .body(zero_copy_arc_body(cached.bytes.clone(), start, end + 1))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
                _ => {
                    return Response::builder()
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(CONTENT_RANGE, format!("bytes */{total}"))
                        .header("Content-Security-Policy", STREAM_SANDBOX_CSP)
                        .header("X-Content-Type-Options", "nosniff")
                        .body(Body::empty())
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
            }
        }
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, safe_mime)
        .header(ACCEPT_RANGES, "bytes")
        .header(CONTENT_LENGTH, total.to_string())
        .header(ETAG, safe_etag)
        .header("Content-Security-Policy", STREAM_SANDBOX_CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header(CACHE_CONTROL, "no-store")
        .body(zero_copy_arc_body(cached.bytes.clone(), 0, total))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Deserialize)]
struct RunEntryReq {
    archive_path: String,
    entry_path: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    encoding: String,
    #[serde(default = "default_true")]
    with_deps: bool,
}

async fn api_archive_run(State(state): State<AppState>, Json(req): Json<RunEntryReq>) -> impl IntoResponse {
    if state.headless {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Disabled in headless mode" }))).into_response();
    }
    let p = PathBuf::from(&req.archive_path);
    let enc = if req.encoding.is_empty() || req.encoding == "auto" { None } else { Some(req.encoding) };
    let st_bg = state.clone();
    let res = tokio::task::spawn_blocking(move || {
        let (pw, _) = auto_resolve_and_record_password(&st_bg, &p, &req.password);
        st_bg.vrun.launch_entry(&p, &req.entry_path, &pw, enc.as_deref(), req.with_deps)
    })
    .await;
    match res {
        Ok(Ok(session)) => (StatusCode::OK, Json(json!({ "ok": true, "session": session }))).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_vrun_sessions(State(state): State<AppState>) -> impl IntoResponse {
    Json(json!({ "sessions": state.vrun.list_sessions() }))
}

#[derive(Deserialize)]
struct VRunCleanupReq {
    #[serde(default)]
    id: String,
}

async fn api_vrun_cleanup(State(state): State<AppState>, Json(req): Json<VRunCleanupReq>) -> impl IntoResponse {
    let removed = if req.id.trim().is_empty() {
        state.stream_cache.clear();
        state.vrun.cleanup_all()
    } else {
        usize::from(state.vrun.cleanup_session(req.id.trim()))
    };
    Json(json!({ "ok": true, "removed": removed, "sessions": state.vrun.list_sessions() }))
}

#[derive(Deserialize)]
struct PackApiReq {
    #[serde(flatten)]
    opts: PackOptions,
    #[serde(default)]
    vault_id: String,
}

async fn api_pack(State(state): State<AppState>, Json(req): Json<PackApiReq>) -> impl IntoResponse {
    let mut opts = req.opts;
    if opts.password.is_empty() && !req.vault_id.is_empty() {
        let secret = state.settings.lock().ok().and_then(|s| {
            s.password_vault.iter().find(|v| v.id == req.vault_id).map(|v| v.secret_b64.clone())
        });
        if let Some(b64) = secret {
            if let Some(pw) = storage::dpapi_unprotect(&b64) {
                opts.password = pw;
                record_vault_use(&state, &req.vault_id);
            }
        }
    }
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

#[derive(Deserialize)]
struct UnlockVaultReq {
    path: String,
    #[serde(default)]
    vault_id: String,
}

async fn api_archive_unlock_vault(State(state): State<AppState>, Json(req): Json<UnlockVaultReq>) -> impl IntoResponse {
    let st_bg = state.clone();
    let p = PathBuf::from(&req.path);
    let specific_id = req.vault_id.trim().to_string();
    let res = tokio::task::spawn_blocking(move || {
        let settings = st_bg.settings.lock().map(|s| s.clone()).unwrap_or_default();
        let origin = crate::engine::security::read_archive_source_sites(&p);
        let matched = if !specific_id.is_empty() {
            let entry = settings
                .password_vault
                .iter()
                .find(|v| v.id == specific_id)
                .ok_or_else(|| anyhow::anyhow!("Vault entry not found"))?;
            let pw = storage::dpapi_unprotect(&entry.secret_b64)
                .ok_or_else(|| anyhow::anyhow!("Failed to decrypt vault entry"))?;
            if !verify_archive_password(&p, &pw) {
                anyhow::bail!("Selected password does not unlock this archive");
            }
            let matched_site = entry
                .sites
                .iter()
                .find(|s| crate::engine::security::site_matches(s, &origin.domains))
                .and_then(|s| crate::engine::security::normalize_site_domain(s));
            VaultMatch {
                id: entry.id.clone(),
                label: entry.label.clone(),
                matched_site,
                password: pw,
            }
        } else {
            resolve_vault_password_for_archive(&p, &settings)
                .ok_or_else(|| anyhow::anyhow!("No matching password found in vault"))?
        };
        let mut info = list_archive(&p, None, &matched.password)?;
        if info.detected_source_sites.is_empty() {
            info.detected_source_sites = origin.domains;
        }
        info.auto_unlocked_label = matched.label.clone();
        info.auto_unlocked_site = matched.matched_site.clone().unwrap_or_default();
        cache_unlocked_password(&st_bg, &p, &matched);
        record_vault_use(&st_bg, &matched.id);
        Ok::<_, anyhow::Error>((matched, info))
    }).await;
    match res {
        Ok(Ok((m, info))) => (
            StatusCode::OK,
            Json(json!({
                "matched_id": m.id,
                "matched_label": m.label,
                "matched_site": m.matched_site.unwrap_or_default(),
                "archive": info,
            })),
        ),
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

async fn api_archive_search(State(state): State<AppState>, Json(req): Json<ArchiveSearchReq>) -> impl IntoResponse {
    let res = tokio::task::spawn_blocking(move || {
        let p = Path::new(&req.path);
        let (pw, _) = auto_resolve_and_record_password(&state, p, &req.password);
        search_archive_content(
            p,
            &req.query,
            req.case_sensitive,
            req.search_content,
            &req.ext_filter,
            req.min_size,
            req.max_size,
            &pw,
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
    let st_bg = state.clone();
    let dest_dir = req.dest_dir.clone();
    let smart_extract = req.smart_extract;
    let delete_after = req.delete_after;
    let auto_vault = req.auto_vault;
    let explicit_pw = req.password.clone();
    let profile = req.profile;
    let archives = req.archives.clone();

    let jobs_opts = tokio::task::spawn_blocking(move || {
        let mut out = Vec::with_capacity(archives.len());
        for arch in archives {
            let pw = if !explicit_pw.is_empty() {
                explicit_pw.clone()
            } else if auto_vault {
                auto_resolve_and_record_password(&st_bg, Path::new(&arch), "").0
            } else {
                String::new()
            };
            out.push(ExtractOptions {
                archive_path: arch,
                dest_dir: dest_dir.clone(),
                smart_extract,
                selected_entries: Vec::new(),
                password: pw,
                encoding: "auto".to_string(),
                overwrite: true,
                profile,
                custom_threads: 0,
                ram_limit_mb: 256,
                preserve_timestamps: true,
                delete_archive_after: delete_after,
            });
        }
        out
    })
    .await
    .unwrap_or_default();

    let mut ids = Vec::with_capacity(jobs_opts.len());
    for e_opts in jobs_opts {
        ids.push(state.jobs.spawn_extract(e_opts));
    }
    Json(json!({ "started": ids.len(), "job_ids": ids }))
}

async fn api_telemetry(State(state): State<AppState>) -> impl IntoResponse {
    let (cpu_pct, ram_mb) = state.jobs.sample_sys();
    Json(json!({ "cpu_pct": cpu_pct, "ram_mb": ram_mb, "active_jobs": state.jobs.active_count() }))
}

async fn api_extract(State(state): State<AppState>, Json(mut opts): Json<ExtractOptions>) -> impl IntoResponse {
    if opts.password.is_empty() {
        let st_bg = state.clone();
        let ap = PathBuf::from(&opts.archive_path);
        if let Ok((pw, _)) = tokio::task::spawn_blocking(move || auto_resolve_and_record_password(&st_bg, &ap, "")).await {
            opts.password = pw;
        }
    }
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
    let mut pw = req.password;
    if pw.is_empty() {
        let st_bg = state.clone();
        let ap = PathBuf::from(&req.archive_path);
        if let Ok((resolved, _)) = tokio::task::spawn_blocking(move || auto_resolve_and_record_password(&st_bg, &ap, "")).await {
            pw = resolved;
        }
    }
    let id = state.jobs.spawn_test(req.archive_path, pw, req.profile);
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
    let mut job_ids = Vec::new();
    let ram_limit = state.settings.lock().map(|s| s.ram_limit_mb.max(256)).unwrap_or(512);
    for arch in req.archives {
        let out_dir = PathBuf::from(&req.output_dir);
        let fmt = req.target_format.trim_start_matches('.').to_string();
        let lvl = req.level;
        let prof = req.profile;
        let arch_p = PathBuf::from(&arch);
        let (resolved_pw, _) = auto_resolve_and_record_password(&state, &arch_p, "");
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
            password: resolved_pw,
            encoding: "auto".to_string(),
            overwrite: true,
            profile: prof,
            custom_threads: 0,
            ram_limit_mb: ram_limit,
            preserve_timestamps: true,
            delete_archive_after: false,
        };
        let p_opts = PackOptions {
            sources: vec![tmp_dir.to_string_lossy().to_string()],
            output_path: out_file.to_string_lossy().to_string(),
            format: fmt.clone(),
            level: lvl,
            method: String::new(),
            profile: prof,
            custom_threads: 0,
            ram_limit_mb: ram_limit,
            smart_auto_store: true,
            password: String::new(),
            aes256: true,
            encrypt_headers: false,
            solid: fmt == "7z",
            split_mb: 0,
            comment: String::new(),
            excludes: Vec::new(),
            base_dir: tmp_dir.to_string_lossy().to_string(),
            delete_sources_after: false,
            verify_after_pack: false,
            sfx: false,
            separate_archives: false,
        };
        let jid = state.jobs.spawn_convert(e_opts, p_opts, tmp_dir);
        job_ids.push(jid);
    }
    Json(json!({ "started": job_ids.len(), "job_ids": job_ids }))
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
        let prev_appearance = (
            s.theme.clone(),
            s.accent.clone(),
            s.font.clone(),
            s.language.clone(),
            s.scale.clone(),
            s.nav_structure.clone(),
            s.icon_pack.clone(),
            s.layout_view.clone(),
            s.icon_only_nav,
            s.reduced_motion,
        );
        let prev_compact = s.compact_mode;

        if let Some(v) = patch.get("theme").and_then(|x| x.as_str()) {
            if let Some(norm) = storage::normalize_ecosystem_theme(v) {
                s.theme = norm.to_string();
            }
        }
        if let Some(v) = patch.get("accent").and_then(|x| x.as_str()) {
            let trimmed = v.trim();
            if trimmed.len() == 7 && trimmed.starts_with('#') && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
                s.accent = trimmed.to_ascii_uppercase();
            }
        }
        if let Some(v) = patch.get("font").and_then(|x| x.as_str()) {
            s.font = storage::normalize_font_name(v);
            s.font_default_v2_migrated = true;
        }
        if let Some(v) = patch.get("language").and_then(|x| x.as_str()) {
            s.language = storage::normalize_language_code(v).unwrap_or("en").to_string();
        }
        if let Some(v) = patch.get("scale").and_then(|x| x.as_str()) {
            let trimmed = v.trim();
            if trimmed.eq_ignore_ascii_case("auto") {
                s.scale = "auto".to_string();
                s.ui_scale = 1.0;
            } else if let Ok(pct) = trimmed.trim_end_matches('%').parse::<u32>() {
                let clamped = pct.clamp(75, 200);
                s.scale = clamped.to_string();
                s.ui_scale = clamped as f64 / 100.0;
            }
        } else if let Some(v) = patch.get("ui_scale").and_then(|x| x.as_f64()) {
            let clamped = v.clamp(0.75, 2.0);
            s.ui_scale = clamped;
            s.scale = if (clamped - 1.0).abs() < 0.01 {
                "auto".to_string()
            } else {
                format!("{}", (clamped * 100.0).round() as u32)
            };
        }
        if let Some(v) = patch.get("close_to_tray").and_then(|x| x.as_bool()) { s.close_to_tray = v; }
        if let Some(v) = patch.get("sync_ecosystem_profile").and_then(|x| x.as_bool()) { s.sync_ecosystem_profile = v; }
        if let Some(v) = patch.get("auto_check_updates").and_then(|x| x.as_bool()) { s.auto_check_updates = v; }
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
        if let Some(v) = patch.get("nav_structure").and_then(|x| x.as_str()) {
            s.nav_structure = crate::models::normalize_nav_structure(v);
        }
        if let Some(v) = patch.get("icon_pack").and_then(|x| x.as_str()) {
            s.icon_pack = crate::models::normalize_icon_pack(v);
        }
        if let Some(v) = patch.get("layout_view").and_then(|x| x.as_str()) {
            s.layout_view = crate::models::normalize_layout_view(v);
        }
        if let Some(v) = patch.get("icon_only_nav").and_then(|x| x.as_bool()) { s.icon_only_nav = v; }
        if let Some(v) = patch.get("reduced_motion").and_then(|x| x.as_bool()) { s.reduced_motion = v; }
        if let Some(v) = patch.get("compact_mode").and_then(|x| x.as_bool()) { s.compact_mode = v; }
        if let Some(v) = patch.get("sidebar_width").and_then(|x| x.as_u64()) {
            s.sidebar_width = (v as u32).clamp(220, 520);
        }
        if let Some(v) = patch.get("sidebar_collapsed").and_then(|x| x.as_bool()) { s.sidebar_collapsed = v; }
        if let Some(v) = patch.get("post_queue_action").and_then(|x| x.as_str()) { s.post_queue_action = v.to_string(); }
        if let Some(v) = patch.get("aes256_default").and_then(|x| x.as_bool()) { s.aes256_default = v; }
        if let Some(v) = patch.get("verify_after_pack").and_then(|x| x.as_bool()) { s.verify_after_pack = v; }
        if let Some(v) = patch.get("settings_modal_w").and_then(|x| x.as_u64()) { s.settings_modal_w = (v as u32).clamp(540, 1800); }
        if let Some(v) = patch.get("settings_modal_h").and_then(|x| x.as_u64()) { s.settings_modal_h = (v as u32).clamp(420, 1200); }
        if let Some(v) = patch.get("skipped_version").and_then(|x| x.as_str()) { s.skipped_version = v.to_string(); }
        if let Some(v) = patch.get("last_dir").and_then(|x| x.as_str()) { s.last_dir = v.to_string(); }

        let next_appearance = (
            s.theme.clone(),
            s.accent.clone(),
            s.font.clone(),
            s.language.clone(),
            s.scale.clone(),
            s.nav_structure.clone(),
            s.icon_pack.clone(),
            s.layout_view.clone(),
            s.icon_only_nav,
            s.reduced_motion,
        );
        if next_appearance != prev_appearance {
            let _ = storage::save_user_appearance_settings(&mut s);
        } else {
            let _ = storage::save_settings(&s);
        }
        if s.compact_mode != prev_compact {
            emit_host(&state, UserEvent::ToggleCompact(Some(s.compact_mode)));
        }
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

fn parse_req_sites(sites: &[String], sites_text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for s in sites {
        if let Some(d) = crate::engine::security::normalize_site_domain(s) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    for d in crate::engine::security::parse_site_list(sites_text) {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

#[derive(Deserialize)]
struct VaultAddReq {
    label: String,
    password: String,
    #[serde(default)]
    sites: Vec<String>,
    #[serde(default)]
    sites_text: String,
    #[serde(default = "default_true")]
    auto_apply: bool,
}

async fn api_vault_add(State(state): State<AppState>, Json(req): Json<VaultAddReq>) -> impl IntoResponse {
    let label = req.label.trim().to_string();
    if label.is_empty() || req.password.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Label and password are required" })));
    }
    let Some(cipher) = storage::dpapi_protect(&req.password) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "DPAPI encryption failed" })));
    };
    let entry = VaultEntry {
        id: format!("pw_{}", rand::random::<u32>()),
        label,
        secret_b64: cipher,
        created_at: chrono::Utc::now().to_rfc3339(),
        sites: parse_req_sites(&req.sites, &req.sites_text),
        auto_apply: req.auto_apply,
        use_count: 0,
        last_used_at: String::new(),
    };
    let list = if let Ok(mut s) = state.settings.lock() {
        s.password_vault.push(entry);
        let _ = storage::save_settings(&s);
        s.password_vault.iter().map(vault_entry_json).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    (StatusCode::OK, Json(json!({ "vault": list })))
}

#[derive(Deserialize)]
struct VaultUpdateReq {
    id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    sites: Option<Vec<String>>,
    #[serde(default)]
    sites_text: Option<String>,
    #[serde(default)]
    auto_apply: Option<bool>,
}

async fn api_vault_update(State(state): State<AppState>, Json(req): Json<VaultUpdateReq>) -> impl IntoResponse {
    let mut found = false;
    let mut err_msg = None;
    let list = if let Ok(mut s) = state.settings.lock() {
        if let Some(v) = s.password_vault.iter_mut().find(|x| x.id == req.id) {
            found = true;
            if let Some(lbl) = req.label {
                let t = lbl.trim();
                if !t.is_empty() {
                    v.label = t.to_string();
                }
            }
            if let Some(pw) = req.password {
                if !pw.is_empty() {
                    match storage::dpapi_protect(&pw) {
                        Some(c) => v.secret_b64 = c,
                        None => err_msg = Some("DPAPI encryption failed"),
                    }
                }
            }
            if req.sites.is_some() || req.sites_text.is_some() {
                v.sites = parse_req_sites(
                    req.sites.as_deref().unwrap_or(&[]),
                    req.sites_text.as_deref().unwrap_or(""),
                );
            }
            if let Some(aa) = req.auto_apply {
                v.auto_apply = aa;
            }
            if err_msg.is_none() {
                let _ = storage::save_settings(&s);
            }
        }
        s.password_vault.iter().map(vault_entry_json).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if let Some(em) = err_msg {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": em })));
    }
    if !found {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Vault entry not found" })));
    }
    if let Ok(mut g) = state.unlocked_passwords.lock() {
        g.retain(|_, m| m.id != req.id);
    }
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
        s.password_vault.iter().map(vault_entry_json).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if let Ok(mut g) = state.unlocked_passwords.lock() {
        g.retain(|_, m| m.id != req.id);
    }
    Json(json!({ "vault": list }))
}

#[derive(Deserialize, Default)]
struct BackupExportReq {
    #[serde(default)]
    return_json: bool,
}

async fn api_backup_export(State(state): State<AppState>, req: Option<Json<BackupExportReq>>) -> impl IntoResponse {
    let return_json = req.map(|r| r.return_json).unwrap_or(false) || state.headless;
    let payload = state
        .settings
        .lock()
        .map(|s| storage::export_safe_backup_json(&s))
        .unwrap_or_else(|_| json!({}));
    if return_json {
        return (StatusCode::OK, Json(json!({ "ok": true, "backup": payload }))).into_response();
    }
    let pretty = serde_json::to_string_pretty(&payload).unwrap_or_default();
    let res = tokio::task::spawn_blocking(move || {
        #[cfg(target_os = "windows")]
        {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("storm_archivator_backup.json")
                .add_filter("JSON", &["json"])
                .save_file()
            {
                fs::write(&path, pretty.as_bytes())?;
                return Ok::<Option<String>, std::io::Error>(Some(path.to_string_lossy().to_string()));
            }
            return Ok(None);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = pretty;
            Ok::<Option<String>, std::io::Error>(None)
        }
    })
    .await;
    match res {
        Ok(Ok(Some(path))) => (StatusCode::OK, Json(json!({ "ok": true, "path": path }))).into_response(),
        Ok(Ok(None)) => (StatusCode::OK, Json(json!({ "ok": false, "cancelled": true }))).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct BackupImportReq {
    #[serde(default)]
    json: String,
}

async fn api_backup_import(State(state): State<AppState>, req: Option<Json<BackupImportReq>>) -> impl IntoResponse {
    let inline_json = req.map(|r| r.json.clone()).unwrap_or_default();
    let raw_opt = if !inline_json.trim().is_empty() {
        Ok(Some(inline_json))
    } else if state.headless {
        Err("No backup JSON provided".to_string())
    } else {
        let picked = tokio::task::spawn_blocking(|| {
            #[cfg(target_os = "windows")]
            {
                if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                    return fs::read_to_string(&path).map(Some).map_err(|e| e.to_string());
                }
                return Ok(None);
            }
            #[cfg(not(target_os = "windows"))]
            {
                Ok::<Option<String>, String>(None)
            }
        })
        .await;
        match picked {
            Ok(v) => v,
            Err(e) => Err(e.to_string()),
        }
    };

    let raw = match raw_opt {
        Ok(Some(r)) => r,
        Ok(None) => return (StatusCode::OK, Json(json!({ "ok": false, "cancelled": true }))).into_response(),
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };

    let imported_res = if let Ok(mut s) = state.settings.lock() {
        match storage::import_safe_backup_json(&s, &raw) {
            Ok(next) => {
                *s = next.clone();
                state.jobs.set_max_concurrent(s.max_concurrent_jobs);
                let _ = storage::save_settings(&s);
                emit_host(&state, UserEvent::TrayThemeChanged(s.theme.clone(), s.accent.clone()));
                emit_host(&state, UserEvent::TrayLangChanged(storage::resolve_language(&s.language)));
                let mut s_pub = s.clone();
                for v in s_pub.password_vault.iter_mut() {
                    v.secret_b64 = "***".to_string();
                }
                Ok(s_pub)
            }
            Err(e) => Err(e.to_string()),
        }
    } else {
        Err("Settings lock error".to_string())
    };
    match imported_res {
        Ok(settings) => (StatusCode::OK, Json(json!({ "ok": true, "settings": settings }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn api_update_check(State(state): State<AppState>) -> impl IntoResponse {
    let info = updater::check_for_updates(&state.http_client).await;
    if let Ok(mut g) = state.last_update.lock() {
        *g = Some(info.clone());
    }
    Json(info)
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct UpdateInstallReq {
    #[serde(default)]
    url: String,
    #[serde(default)]
    asset_name: String,
    #[serde(default)]
    notes: String,
}

async fn api_update_install(State(state): State<AppState>, Json(req): Json<UpdateInstallReq>) -> impl IntoResponse {
    // Strictly use server-verified release metadata from `state.last_update`; ignore untrusted client url/notes overrides.
    let server_info = state.last_update.lock().ok().and_then(|g| g.clone());
    let Some(info) = server_info else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No verified update metadata available; check for updates first" })),
        );
    };
    if !info.has_update {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "No update available" })));
    }
    let req_url = req.url.trim();
    let (verified_url, verified_asset) = if !req_url.is_empty() && !info.sgw_download_url.is_empty() && req_url == info.sgw_download_url {
        (info.sgw_download_url.clone(), info.sgw_asset_name.clone())
    } else if !req_url.is_empty() && !info.github_download_url.is_empty() && req_url == info.github_download_url {
        (info.github_download_url.clone(), info.github_asset_name.clone())
    } else {
        (info.download_url.clone(), info.asset_name.clone())
    };
    if verified_url.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No verified update download URL available" })),
        );
    }
    let exp = updater::extract_expected_sha256(&info.notes, &verified_asset);
    match updater::download_and_verify_installer(&state.http_client, &verified_url, &verified_asset, exp).await {
        Ok(path) => {
            storage::append_log("INFO", &format!("Update verified and launching: {}", path.display()));
            emit_host(&state, UserEvent::LaunchUpdate(path.to_string_lossy().to_string()));
            (StatusCode::OK, Json(json!({ "ok": true, "path": path.to_string_lossy().to_string() })))
        }
        Err(e) => {
            storage::append_log("ERROR", &format!("Update verification failed: {e}"));
            (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() })))
        }
    }
}

async fn api_diagnostics_export(State(state): State<AppState>) -> impl IntoResponse {
    let headless = state.headless;
    let res = tokio::task::spawn_blocking(move || {
        let default_name = format!(
            "storm_archivator_diag_{}.zip",
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        if headless {
            let p = storage::data_dir().join(&default_name);
            return storage::export_diagnostics_bundle(&p).map(|x| Some(x.to_string_lossy().to_string()));
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(&default_name)
                .add_filter("ZIP", &["zip"])
                .save_file()
            {
                return storage::export_diagnostics_bundle(&path).map(|x| Some(x.to_string_lossy().to_string()));
            }
            Ok(None)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let p = storage::data_dir().join(&default_name);
            storage::export_diagnostics_bundle(&p).map(|x| Some(x.to_string_lossy().to_string()))
        }
    })
    .await;
    match res {
        Ok(Ok(Some(path))) => (StatusCode::OK, Json(json!({ "ok": true, "path": path }))).into_response(),
        Ok(Ok(None)) => (StatusCode::OK, Json(json!({ "ok": false, "cancelled": true }))).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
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

fn validate_open_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "github.com" | "stormgamesworld.ru" | "www.stormgamesworld.ru"
    ) {
        return None;
    }
    Some(parsed.to_string())
}

async fn api_window_action(State(state): State<AppState>, Json(req): Json<WinActionReq>) -> impl IntoResponse {
    match req.action.as_str() {
        "minimize" => emit_host(&state, UserEvent::MinimizeWindow),
        "maximize" => emit_host(&state, UserEvent::ToggleMaximize),
        "close" => emit_host(&state, UserEvent::RequestClose),
        "exit" => emit_host(&state, UserEvent::ExitApp),
        "compact" => {
            let opt = match req.arg.trim() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            };
            emit_host(&state, UserEvent::ToggleCompact(opt));
        }
        "open_data_dir" => {
            let _ = open::that(storage::data_dir());
        }
        "drag" => emit_host(&state, UserEvent::DragWindow),
        "resize" => {
            if !matches!(req.arg.as_str(), "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw") {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "Invalid resize direction" })),
                )
                    .into_response();
            }
            emit_host(&state, UserEvent::DragResizeWindow(req.arg));
        }
        "pick_archive" => emit_host(&state, UserEvent::PickArchive),
        "pick_files" => emit_host(&state, UserEvent::PickFilesToPack),
        "pick_folder" => emit_host(&state, UserEvent::PickFolderToPack),
        "pick_extract_dir" => emit_host(&state, UserEvent::PickExtractDir(req.arg)),
        "pick_output" => emit_host(&state, UserEvent::PickOutputArchive(req.arg, req.arg2)),
        "pick_add_to_archive" => emit_host(&state, UserEvent::PickFilesToAddToArchive(req.arg)),
        "pick_file_for" => emit_host(&state, UserEvent::PickFileForInput(req.arg)),
        "show_explorer" => {
            let trimmed = req.arg.trim();
            if trimmed.is_empty()
                || req.arg.chars().any(|c| c.is_control())
                || !Path::new(trimmed).exists()
            {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "Invalid path for show_explorer" })),
                )
                    .into_response();
            }
            emit_host(&state, UserEvent::ShowInExplorer(trimmed.to_string()));
        }
        "open_url" => {
            let Some(safe_url) = validate_open_url(&req.arg) else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "Disallowed or invalid URL" })),
                )
                    .into_response();
            };
            let _ = open::that(&safe_url);
        }
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Unknown window action" })),
            )
                .into_response();
        }
    }
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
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
        match r.recv().await {
            Ok(msg) => Some((msg, r)),
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                let resync = json!({ "type": "resync", "skipped": skipped }).to_string();
                Some((resync, r))
            }
            Err(broadcast::error::RecvError::Closed) => None,
        }
    })
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/ui/fonts.css", get(|| serve_asset("text/css; charset=utf-8", embedded_fonts::UI_FONTS_CSS.as_bytes())))
        .route("/fonts/{name}", get(api_font_file))
        .route("/ui/styles.css", get(|| serve_asset("text/css; charset=utf-8", UI_STYLES_CSS.as_bytes())))
        .route("/ui/i18n.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_I18N_JS.as_bytes())))
        .route("/ui/storm_uniform_icon_grid.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_UNIFORM_GRID_JS.as_bytes())))
        .route("/ui/charts.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_CHARTS_JS.as_bytes())))
        .route("/ui/guide.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_GUIDE_JS.as_bytes())))
        .route("/ui/app.js", get(|| serve_asset("application/javascript; charset=utf-8", UI_APP_JS.as_bytes())))
        .route("/icon.png", get(|| serve_asset("image/png", ICON_PNG_BYTES)))
        .route("/favicon.ico", get(|| serve_asset("image/png", ICON_PNG_BYTES)))
        .route("/assets/guide/{name}", get(api_guide_img))
        .route("/api/bootstrap", get(api_bootstrap))
        .route("/api/fs/list", get(api_fs_list))
        .route("/api/archive/open", post(api_archive_open))
        .route("/api/archive/preview", post(api_archive_preview))
        .route("/api/archive/stream", get(api_archive_stream))
        .route("/api/archive/run", post(api_archive_run))
        .route("/api/vrun/sessions", get(api_vrun_sessions))
        .route("/api/vrun/cleanup", post(api_vrun_cleanup))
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
        .route("/api/backup/export", post(api_backup_export))
        .route("/api/backup/import", post(api_backup_import))
        .route("/api/shell/context", post(api_shell_context))
        .route("/api/shell/assoc", post(api_shell_assoc))
        .route("/api/vault/add", post(api_vault_add))
        .route("/api/vault/update", post(api_vault_update))
        .route("/api/vault/delete", post(api_vault_delete))
        .route("/api/update/check", post(api_update_check))
        .route("/api/update/install", post(api_update_install))
        .route("/api/diagnostics/export", post(api_diagnostics_export))
        .route("/api/window", post(api_window_action))
        .route("/api/cli-action", post(api_cli_action))
        .route("/api/events", get(api_events))
        .layer(middleware::from_fn_with_state(state.clone(), auth_mw))
        .with_state(state)
}

pub async fn start_server(state: AppState, bind_port: u16) -> anyhow::Result<SocketAddr> {
    let addr = SocketAddr::from(([127, 0, 0, 1], bind_port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    state.bound_port.store(local.port(), Ordering::SeqCst);
    let app = build_router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(local)
}
