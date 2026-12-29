use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::engine::entropy::RECOMMENDED_EXTENSIONS;
use crate::engine::scheduler::ResourceProfile;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveEntry {
    pub index: usize,
    pub path: String,
    pub raw_name_b64: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub packed_size: u64,
    pub ratio: f64,
    pub method: String,
    pub modified: String,
    pub crc32: u32,
    pub encrypted: bool,
    pub comment: String,
    pub attributes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveInfo {
    pub path: String,
    pub file_name: String,
    pub format: String,
    pub format_display: String,
    pub file_size: u64,
    pub total_uncompressed: u64,
    pub total_packed: u64,
    pub ratio: f64,
    pub entry_count: usize,
    pub file_count: usize,
    pub dir_count: usize,
    pub comment: String,
    pub is_encrypted: bool,
    pub is_split: bool,
    pub volume_count: usize,
    pub supports_write: bool,
    pub encoding_used: String,
    pub entries: Vec<ArchiveEntry>,
    pub load_ms: f64,
    #[serde(default)]
    pub detected_source_sites: Vec<String>,
    #[serde(default)]
    pub auto_unlocked_label: String,
    #[serde(default)]
    pub auto_unlocked_site: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackOptions {
    pub sources: Vec<String>,
    pub output_path: String,
    #[serde(default = "default_zip_format")]
    pub format: String,
    #[serde(default = "default_level")]
    pub level: u32,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub profile: ResourceProfile,
    #[serde(default)]
    pub custom_threads: usize,
    #[serde(default = "default_ram_mb")]
    pub ram_limit_mb: usize,
    #[serde(default = "default_true")]
    pub smart_auto_store: bool,
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_true")]
    pub aes256: bool,
    #[serde(default)]
    pub encrypt_headers: bool,
    #[serde(default)]
    pub solid: bool,
    #[serde(default)]
    pub split_mb: u64,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub excludes: Vec<String>,
    #[serde(default)]
    pub base_dir: String,
    #[serde(default)]
    pub delete_sources_after: bool,
    #[serde(default)]
    pub verify_after_pack: bool,
    #[serde(default)]
    pub sfx: bool,
    #[serde(default)]
    pub separate_archives: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractOptions {
    pub archive_path: String,
    pub dest_dir: String,
    #[serde(default)]
    pub smart_extract: bool,
    #[serde(default)]
    pub selected_entries: Vec<String>,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub encoding: String,
    #[serde(default = "default_true")]
    pub overwrite: bool,
    #[serde(default)]
    pub profile: ResourceProfile,
    #[serde(default)]
    pub custom_threads: usize,
    #[serde(default = "default_ram_mb")]
    pub ram_limit_mb: usize,
    #[serde(default)]
    pub preserve_timestamps: bool,
    #[serde(default)]
    pub delete_archive_after: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
    pub ext: String,
    pub is_archive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedSample {
    pub ts_ms: u64,
    pub mb_s: f64,
    pub cpu_pct: f32,
    pub ram_mb: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSnapshot {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub source: String,
    pub target: String,
    pub format: String,
    pub status: JobStatus,
    pub progress_pct: f64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: usize,
    pub files_total: usize,
    pub current_file: String,
    pub speed_mb_s: f64,
    pub avg_speed_mb_s: f64,
    pub ratio_pct: f64,
    pub elapsed_ms: u64,
    pub eta_ms: u64,
    pub output_size: u64,
    pub error: String,
    pub warnings: Vec<String>,
    pub speed_history: Vec<SpeedSample>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HashReport {
    pub path: String,
    pub size: u64,
    pub crc32: String,
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub sha512: String,
    pub blake3: String,
    pub elapsed_ms: f64,
    pub speed_mb_s: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkRow {
    pub tool: String,
    pub format: String,
    pub profile: String,
    pub corpus_mb: f64,
    pub output_mb: f64,
    pub ratio_pct: f64,
    pub pack_ms: f64,
    pub pack_mb_s: f64,
    pub unpack_ms: f64,
    pub unpack_mb_s: f64,
    pub peak_ram_mb: f64,
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntry {
    pub id: String,
    pub label: String,
    pub secret_b64: String,
    pub created_at: String,
    #[serde(default)]
    pub sites: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_apply: bool,
    #[serde(default)]
    pub use_count: u64,
    #[serde(default)]
    pub last_used_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default = "default_font")]
    pub font: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_scale")]
    pub scale: String,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f64,
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default)]
    pub close_default_v2_migrated: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub font_default_v2_migrated: bool,
    #[serde(default = "default_zip_format")]
    pub default_format: String,
    #[serde(default = "default_level")]
    pub default_level: u32,
    #[serde(default)]
    pub resource_profile: ResourceProfile,
    #[serde(default = "default_threads")]
    pub custom_threads: usize,
    #[serde(default = "default_ram_mb")]
    pub ram_limit_mb: usize,
    #[serde(default = "default_true")]
    pub smart_auto_store: bool,
    #[serde(default = "default_true")]
    pub smart_extract: bool,
    #[serde(default = "default_max_jobs")]
    pub max_concurrent_jobs: usize,
    #[serde(default = "default_true")]
    pub aes256_default: bool,
    #[serde(default = "default_true")]
    pub verify_after_pack: bool,
    #[serde(default)]
    pub context_menu_enabled: bool,
    #[serde(default = "default_assoc_exts")]
    pub associated_extensions: Vec<String>,
    #[serde(default)]
    pub recent_archives: Vec<String>,
    #[serde(default = "default_settings_w")]
    pub settings_modal_w: u32,
    #[serde(default = "default_settings_h")]
    pub settings_modal_h: u32,
    #[serde(default)]
    pub skipped_version: String,
    #[serde(default)]
    pub last_dir: String,
    #[serde(default)]
    pub password_vault: Vec<VaultEntry>,
    #[serde(default = "default_nav_structure")]
    pub nav_structure: String,
    #[serde(default = "default_icon_pack")]
    pub icon_pack: String,
    #[serde(default = "default_layout_view")]
    pub layout_view: String,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u32,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub post_queue_action: String,
    #[serde(default)]
    pub window_x: Option<i32>,
    #[serde(default)]
    pub window_y: Option<i32>,
    #[serde(default)]
    pub window_w: Option<u32>,
    #[serde(default)]
    pub window_h: Option<u32>,
    #[serde(default)]
    pub window_maximized: bool,
    #[serde(default = "default_true")]
    pub sync_ecosystem_profile: bool,
    #[serde(default)]
    pub compact_mode: bool,
    #[serde(default)]
    pub icon_only_nav: bool,
    #[serde(default)]
    pub reduced_motion: bool,
    #[serde(default)]
    pub ecosystem_appearance_rev: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EcosystemProfile {
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub scale: Option<serde_json::Value>,
    #[serde(default)]
    pub ui_scale: Option<serde_json::Value>,
    #[serde(default)]
    pub nav_structure: Option<String>,
    #[serde(default)]
    pub icon_pack: Option<String>,
    #[serde(default)]
    pub layout_view: Option<String>,
    #[serde(default)]
    pub icon_only_nav: Option<bool>,
    #[serde(default)]
    pub reduced_motion: Option<bool>,
    #[serde(default)]
    pub change_source: Option<String>,
    #[serde(default)]
    pub appearance_rev: Option<u64>,
    #[serde(default)]
    pub appearance_changed_at: Option<String>,
    #[serde(default)]
    pub source_app: Option<String>,
    #[serde(default)]
    pub updated_by: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

impl EcosystemProfile {
    pub fn is_explicit_user_appearance(&self) -> bool {
        self.change_source
            .as_deref()
            .map(|s| s.trim().eq_ignore_ascii_case("user_appearance"))
            .unwrap_or(false)
    }
}

pub const CANONICAL_FONTS: &[&str] = &[
    "Century Gothic",
    "Inter",
    "Plus Jakarta Sans",
    "Geist",
    "Manrope",
    "Outfit",
    "Montserrat",
    "Rubik",
    "Rajdhani",
    "JetBrains Mono",
    "Cascadia Code",
];

pub fn canonical_font_name(raw: &str) -> Option<&'static str> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    match t {
        "Inter Variable" => return Some("Inter"),
        "Geist Sans" => return Some("Geist"),
        "Orbitron" => return Some("Rajdhani"),
        "Fira Code" => return Some("Cascadia Code"),
        _ => {}
    }
    CANONICAL_FONTS
        .iter()
        .copied()
        .find(|f| f.eq_ignore_ascii_case(t))
}

pub fn normalize_font_name(raw: &str) -> String {
    canonical_font_name(raw)
        .unwrap_or("Century Gothic")
        .to_string()
}

pub fn normalize_nav_structure(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "s1" | "s2" | "s3" | "s4" | "s5" => raw.trim().to_ascii_lowercase(),
        _ => "s1".to_string(),
    }
}

pub fn normalize_icon_pack(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "minimal" | "studio_3d" | "neon_prism" | "jewel_craft" | "aurora_glass" => {
            raw.trim().to_ascii_lowercase()
        }
        _ => "studio_3d".to_string(),
    }
}

pub fn normalize_layout_view(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "flagship" | "compact" | "minimal" | "cybergrid" => raw.trim().to_ascii_lowercase(),
        _ => "flagship".to_string(),
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            accent: default_accent(),
            font: default_font(),
            language: default_language(),
            scale: default_scale(),
            ui_scale: default_ui_scale(),
            close_to_tray: false,
            close_default_v2_migrated: true,
            auto_check_updates: true,
            font_default_v2_migrated: true,
            default_format: default_zip_format(),
            default_level: default_level(),
            resource_profile: ResourceProfile::Balanced,
            custom_threads: default_threads(),
            ram_limit_mb: default_ram_mb(),
            smart_auto_store: true,
            smart_extract: true,
            max_concurrent_jobs: default_max_jobs(),
            aes256_default: true,
            verify_after_pack: true,
            context_menu_enabled: false,
            associated_extensions: default_assoc_exts(),
            recent_archives: Vec::new(),
            settings_modal_w: default_settings_w(),
            settings_modal_h: default_settings_h(),
            skipped_version: String::new(),
            last_dir: String::new(),
            password_vault: Vec::new(),
            nav_structure: default_nav_structure(),
            icon_pack: default_icon_pack(),
            layout_view: default_layout_view(),
            sidebar_width: default_sidebar_width(),
            sidebar_collapsed: false,
            post_queue_action: String::new(),
            window_x: None,
            window_y: None,
            window_w: None,
            window_h: None,
            window_maximized: false,
            sync_ecosystem_profile: true,
            compact_mode: false,
            icon_only_nav: false,
            reduced_motion: false,
            ecosystem_appearance_rev: 0,
        }
    }
}

fn default_theme() -> String { "day".to_string() }
fn default_accent() -> String { "#8B5CF6".to_string() }
fn default_font() -> String { "Century Gothic".to_string() }
fn default_nav_structure() -> String { "s1".to_string() }
fn default_icon_pack() -> String { "studio_3d".to_string() }
fn default_layout_view() -> String { "flagship".to_string() }
fn default_sidebar_width() -> u32 { 268 }
fn default_language() -> String { "auto".to_string() }
fn default_scale() -> String { "auto".to_string() }
fn default_ui_scale() -> f64 { 1.0 }
fn default_zip_format() -> String { "zip".to_string() }
fn default_level() -> u32 { 3 }
fn default_ram_mb() -> usize { 256 }
fn default_max_jobs() -> usize { 2 }
fn default_true() -> bool { true }
fn default_settings_w() -> u32 { 980 }
fn default_settings_h() -> u32 { 760 }
fn default_threads() -> usize {
    std::thread::available_parallelism().map(|n| (n.get() / 2).max(2)).unwrap_or(4)
}
fn default_assoc_exts() -> Vec<String> {
    RECOMMENDED_EXTENSIONS.iter().map(|s| s.to_string()).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub title: String,
    pub notes: String,
    pub download_url: String,
    pub source: String,
    pub asset_name: String,
    pub checked_at: String,
    pub published_at: String,
    pub asset_size: u64,
    pub release_url: String,
    pub sgw_download_url: String,
    pub sgw_asset_name: String,
    pub sgw_asset_size: u64,
    pub sgw_release_url: String,
    pub github_download_url: String,
    pub github_asset_name: String,
    pub github_asset_size: u64,
    pub github_release_url: String,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct TrayThemeColors {
    pub bg: u32,
    pub border: u32,
    pub hover: u32,
    pub sep: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
}

fn hex_to_colorref(hex: &str, fallback: u32) -> u32 {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return fallback;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok();
    let g = u8::from_str_radix(&h[2..4], 16).ok();
    let b = u8::from_str_radix(&h[4..6], 16).ok();
    match (r, g, b) {
        (Some(r), Some(g), Some(b)) => (r as u32) | ((g as u32) << 8) | ((b as u32) << 16),
        _ => fallback,
    }
}

pub fn theme_tray_colors(theme: &str, accent: &str) -> TrayThemeColors {
    let acc = hex_to_colorref(accent, 0x00F65C8B);
    match theme.trim().to_ascii_lowercase().as_str() {
        "night" | "dark" => TrayThemeColors {
            bg: 0x00080504,
            border: acc,
            hover: 0x003E281E,
            sep: 0x0032211A,
            text: 0x00FAF2EE,
            muted: 0x00C2A79A,
            accent: acc,
        },
        "day" => TrayThemeColors {
            bg: 0x00FBF6F4,
            border: acc,
            hover: 0x00F5E9E3,
            sep: 0x00E4D8D0,
            text: 0x00271811,
            muted: 0x0065554B,
            accent: acc,
        },
        "dream" => TrayThemeColors {
            bg: 0x001E1216,
            border: acc,
            hover: 0x003A242D,
            sep: 0x00322027,
            text: 0x00FCF6F8,
            muted: 0x00D8B4C2,
            accent: acc,
        },
        "gothic" => TrayThemeColors {
            bg: 0x000C0A0C,
            border: acc,
            hover: 0x00291F29,
            sep: 0x00221A22,
            text: 0x00F5EFF5,
            muted: 0x00B8A8B8,
            accent: acc,
        },
        "blade" => TrayThemeColors {
            bg: 0x00120E14,
            border: acc,
            hover: 0x002E2434,
            sep: 0x00261E2B,
            text: 0x00F6F4F8,
            muted: 0x00C2B6CC,
            accent: acc,
        },
        "electro" => TrayThemeColors {
            bg: 0x00161006,
            border: acc,
            hover: 0x0034250E,
            sep: 0x002A1E0C,
            text: 0x00FCFBF6,
            muted: 0x00C4D4DC,
            accent: acc,
        },
        "city" => TrayThemeColors {
            bg: 0x00141210,
            border: acc,
            hover: 0x002D2824,
            sep: 0x0024201D,
            text: 0x00F8F7F6,
            muted: 0x00BEB8B2,
            accent: acc,
        },
        "fantasy" => TrayThemeColors {
            bg: 0x0024130E,
            border: 0x0037AFD4,
            hover: 0x005C2935,
            sep: 0x004E242D,
            text: 0x00C3F9FE,
            muted: 0x00DEB8CB,
            accent: acc,
        },
        "cyberpunk" | "cyberpunk_2077" => TrayThemeColors {
            bg: 0x00100A0B,
            border: 0x0009EEFC,
            hover: 0x0047182A,
            sep: 0x003E1424,
            text: 0x00FCFAF8,
            muted: 0x00FCD37D,
            accent: acc,
        },
        "warhammer" | "warhammer_40k" => TrayThemeColors {
            bg: 0x00080A0C,
            border: 0x00048ACA,
            hover: 0x00242C38,
            sep: 0x00202730,
            text: 0x00C7F3FE,
            muted: 0x008CA9BD,
            accent: acc,
        },
        "elemental" | "elements" => TrayThemeColors {
            bg: 0x00181309,
            border: acc,
            hover: 0x0046381B,
            sep: 0x003C3119,
            text: 0x00FDFAEF,
            muted: 0x00CFC18F,
            accent: acc,
        },
        "storm" | "energy" => TrayThemeColors {
            bg: 0x001A0B07,
            border: acc,
            hover: 0x0062311D,
            sep: 0x00522A1A,
            text: 0x00FFF5F1,
            muted: 0x00E4B49E,
            accent: acc,
        },
        _ => TrayThemeColors {
            // MIDNIGHT
            bg: 0x00180B0D,
            border: acc,
            hover: 0x0052262E,
            sep: 0x00502D32,
            text: 0x00FCFAF8,
            muted: 0x00D8A9B5,
            accent: acc,
        },
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SnapMaxRect {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl SnapMaxRect {
    pub fn contains_client_point(&self, x: i32, y: i32) -> bool {
        self.visible
            && self.w > 0
            && self.h > 0
            && x >= self.x
            && x < self.x.saturating_add(self.w)
            && y >= self.y
            && y < self.y.saturating_add(self.h)
    }
}

#[derive(Debug, Clone)]
pub enum UserEvent {
    UiReady,
    ShowWindow,
    HideToTray,
    MinimizeWindow,
    ToggleMaximize,
    ToggleFullscreen,
    ExitFullscreen,
    RequestClose,
    ToggleCompact(Option<bool>),
    UpdateSnapOverlay(SnapMaxRect),
    SyncWindowLayout,
    DragWindow,
    DragResizeWindow(String),
    ExitApp,
    TrayThemeChanged(String, String),
    TrayLangChanged(String),
    TrayTooltip(String),
    TrayBalloon(String, String),
    TaskbarProgress(u64, u64),
    EvalJs(String),
    CliAction(String, Vec<String>),
    FilesDropped(Vec<String>),
    PickArchive,
    PickFilesToPack,
    PickFolderToPack,
    PickExtractDir(String),
    PickOutputArchive(String, String),
    PickFilesToAddToArchive(String),
    PickFileForInput(String),
    LaunchUpdate(String),
    CheckUpdateNow,
    ShowInExplorer(String),
    RefreshElevatedDrop,
}

/// Exact WebView2 startup background RGBA for all 13 STORM HYPERION 2026 themes
/// so first paint never flashes white or mismatched dark chrome.
pub fn theme_bg_rgba(theme: &str) -> (u8, u8, u8, u8) {
    match theme.trim().to_ascii_lowercase().as_str() {
        "day" | "storm day" | "storm_day" | "storm-day" => (248, 250, 253, 255),
        "night" | "storm night" | "storm_night" | "storm-night" | "dark" => (6, 7, 10, 255),
        "midnight" | "storm midnight" | "storm_midnight" | "storm-midnight" => (10, 9, 28, 255),
        "dream" | "storm dream" | "storm_dream" | "storm-dream" => (228, 210, 252, 255),
        "elements" | "storm elements" | "storm_elements" | "storm-elements" | "elemental" => {
            (239, 237, 228, 255)
        }
        "gothic" | "storm gothic" | "storm_gothic" | "storm-gothic" => (16, 11, 20, 255),
        "energy" | "storm energy" | "storm_energy" | "storm-energy" | "storm" => (9, 18, 30, 255),
        "blade" | "storm blade" | "storm_blade" | "storm-blade" => (15, 18, 22, 255),
        "electro" | "storm electro" | "storm_electro" | "storm-electro" => (6, 21, 34, 255),
        "fantasy" | "storm fantasy" | "storm_fantasy" | "storm-fantasy" => (19, 14, 36, 255),
        "cyberpunk_2077"
        | "storm cyberpunk 2077"
        | "storm_cyberpunk_2077"
        | "storm-cyberpunk-2077"
        | "cyberpunk" => (8, 7, 12, 255),
        "warhammer_40k"
        | "storm warhammer 40k"
        | "storm_warhammer_40k"
        | "storm-warhammer-40k"
        | "warhammer" => (11, 9, 8, 255),
        "city" | "storm city" | "storm_city" | "storm-city" => (185, 195, 209, 255),
        _ => (248, 250, 253, 255),
    }
}

/// Clamp desired window position and dimensions cleanly inside a monitor work area.
pub fn clamp_rect_to_work_area(
    desired_x: Option<i32>,
    desired_y: Option<i32>,
    desired_w: i32,
    desired_h: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
) -> (i32, i32, i32, i32) {
    let work_w = (work_right - work_left).max(420);
    let work_h = (work_bottom - work_top).max(500);
    let w = desired_w.clamp(420_i32.min(work_w), work_w);
    let h = desired_h.clamp(500_i32.min(work_h), work_h);
    let max_x = (work_right - w).max(work_left);
    let max_y = (work_bottom - h).max(work_top);
    let x = match desired_x {
        Some(dx) => dx.clamp(work_left, max_x),
        None => work_left + ((work_right - work_left) - w).max(0) / 2,
    };
    let y = match desired_y {
        Some(dy) => dy.clamp(work_top, max_y),
        None => work_top + ((work_bottom - work_top) - h).max(0) / 2,
    };
    (x, y, w, h)
}

/// Guard against persisting maximized or full-work-area dimensions as normal restored bounds.
pub fn should_persist_normal_bounds(
    is_max: bool,
    w: u32,
    h: u32,
    work_w: i32,
    work_h: i32,
) -> bool {
    if is_max || w < 420 || h < 480 {
        return false;
    }
    if work_w > 0 && work_h > 0 {
        let ww = work_w as u32;
        let wh = work_h as u32;
        if w >= ww.saturating_sub(2) && h >= wh.saturating_sub(2) {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewPayload {
    pub entry_path: String,
    pub file_name: String,
    pub size: u64,
    pub kind: String, // "text" | "image" | "video" | "audio" | "pdf" | "html" | "hex" | "binary"
    pub mime: String,
    pub content: String,
    pub truncated: bool,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub streamable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemInfo {
    pub version: String,
    pub cpu_brand: String,
    pub logical_cores: usize,
    pub physical_cores: usize,
    pub total_ram_mb: u64,
    pub portable: bool,
    pub data_dir: String,
    pub exe_path: String,
    pub detected_winrar: Option<String>,
    pub detected_7zip: Option<String>,
    pub os_language: String,
    pub formats_count: usize,
    pub extra: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveSearchHit {
    pub path: String,
    pub match_kind: String, // "name" | "content"
    pub size: u64,
    pub line: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveSearchReport {
    pub query: String,
    pub scanned_files: usize,
    pub hits: Vec<ArchiveSearchHit>,
    pub truncated: bool,
    pub elapsed_ms: f64,
}
