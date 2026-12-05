//! The cleanup targets, one module per target or family of targets, ported
//! from the PowerShell version (the file each one comes from is named in its
//! header).

pub mod shader_cache;
pub mod temp_files;
pub mod thumbnail_cache;

use std::path::Path;

/// `root\relative`, like PowerShell's Join-Path.
fn join(root: &str, relative: &str) -> String {
    Path::new(root).join(relative).to_string_lossy().into_owned()
}
