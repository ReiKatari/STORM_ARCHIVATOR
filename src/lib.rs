pub mod embedded_fonts;
pub mod engine;
pub mod formats;
pub mod models;
pub mod security;
pub mod storage;
pub mod taskbar;
#[cfg(target_os = "windows")]
pub mod tray;
pub mod updater;
pub mod web;
pub mod win_shell;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
