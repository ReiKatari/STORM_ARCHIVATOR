use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Result};

use crate::engine::zip_fast::{pack_zip, patch_zip_offsets_for_sfx, ProgressSink};
use crate::models::PackOptions;
use crate::storage::exe_dir;

/// Locate the compiled `storm_sfx.exe` stub alongside the main executable.
pub fn locate_sfx_stub() -> Option<PathBuf> {
    let candidates = [
        exe_dir().join("storm_sfx.exe"),
        PathBuf::from("target/release/storm_sfx.exe"),
        PathBuf::from("target/debug/storm_sfx.exe"),
    ];
    for c in candidates {
        if c.exists() {
            return Some(c);
        }
    }
    None
}

/// Build a native self-extracting Windows `.exe` archive:
/// `[storm_sfx.exe stub] + [HyperZIP archive with Central Directory offsets shifted by stub.len()]`.
/// Compatible with BOTH standalone double-click extraction AND opening in 7-Zip / WinRAR / STORM ARCHIVATOR!
pub fn create_sfx_archive(opts: &PackOptions, progress: Arc<dyn ProgressSink>) -> Result<u64> {
    if !opts.password.is_empty() {
        return Err(anyhow!(
            "Password-protected SFX archives are not supported by the native stub; use encrypted ZIP or 7Z instead."
        ));
    }
    let stub_path = locate_sfx_stub()
        .ok_or_else(|| anyhow!("SFX stub binary (storm_sfx.exe) not found next to STORM ARCHIVATOR"))?;
    let stub_bytes = fs::read(&stub_path)?;
    let stub_len = stub_bytes.len() as u64;

    let mut out_path = PathBuf::from(&opts.output_path);
    if out_path.extension().and_then(|e| e.to_str()).map(|s| !s.eq_ignore_ascii_case("exe")).unwrap_or(true) {
        out_path.set_extension("exe");
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_zip = std::env::temp_dir().join(format!("storm_sfx_{}.zip", rand::random::<u64>()));
    let mut inner_opts = opts.clone();
    inner_opts.format = "zip".to_string();
    inner_opts.output_path = tmp_zip.to_string_lossy().to_string();
    inner_opts.split_mb = 0;
    inner_opts.sfx = false;

    let res = pack_zip(&inner_opts, progress.clone());
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp_zip);
        return Err(e);
    }

    let mut zip_bytes = fs::read(&tmp_zip)?;
    let _ = fs::remove_file(&tmp_zip);

    patch_zip_offsets_for_sfx(&mut zip_bytes, stub_len)?;

    let mut out = BufWriter::with_capacity(8 * 1024 * 1024, File::create(&out_path)?);
    out.write_all(&stub_bytes)?;
    out.write_all(&zip_bytes)?;
    out.flush()?;
    let total = stub_len + zip_bytes.len() as u64;
    progress.on_output_bytes(total);
    Ok(total)
}
