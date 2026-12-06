//! The cleanup targets, one module per target or family of targets, ported
//! from the PowerShell version (the file each one comes from is named in its
//! header).

pub mod app_cache;
pub mod chromium;
pub mod conda;
pub mod defender;
pub mod delivery_optimization;
pub mod disk_cleanup;
pub mod edge;
pub mod error_reports;
pub mod firefox;
pub mod internet_cache;
pub mod memory_dumps;
pub mod netbeans;
pub mod nvidia;
pub mod pip;
pub mod poetry;
pub mod recycle_bin;
pub mod screenshots;
pub mod shader_cache;
pub mod temp_files;
pub mod thumbnail_cache;
pub mod uv;
pub mod windows_logs;
pub mod windows_setup;
pub mod windows_update;
pub mod zotero;

use std::path::Path;

/// `root\relative`, like PowerShell's Join-Path.
fn join(root: &str, relative: &str) -> String {
    Path::new(root).join(relative).to_string_lossy().into_owned()
}
