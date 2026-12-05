//! Shared helpers for app cache targets, from AppCleanup/AppCache.ps1:
//! analysis and cleanup of a set of cache folders that belong to one app.
//!
//! Callers find the folders themselves, each checked with `is_real_folder` so
//! a link cannot redirect the deletion, and find them again in `clean` rather
//! than trusting the analysis. The folders are emptied through
//! `measured_folder_set_deletion`, which runs `path_safety_issue` on each and
//! skips files in use. Asking to close a running app is ported with the first
//! target that needs it.

use std::path::{Path, PathBuf};

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, CleanOutcome};

/// %USERPROFILE%\AppData\LocalLow, next to `local_app_data`.
pub fn local_low(local_app_data: &str) -> String {
    let parent = Path::new(local_app_data).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    super::join(&parent, "LocalLow")
}

/// The paths that are real folders inside `base` (no link on the way).
pub fn existing_folders(paths: &[String], base: &str) -> Vec<String> {
    paths.iter().filter(|path| filesystem::is_real_folder(path, base)).cloned().collect()
}

/// `root` after the path safety checks; an error when it is unsafe or a link.
pub fn checked_app_root(root: &str, app_name: &str) -> Result<String, String> {
    if let Some(issue) = filesystem::safety_issue(root) {
        return Err(format!("Refusing to clean {app_name} data: {issue}"));
    }
    if let Ok(metadata) = std::fs::symlink_metadata(root)
        && filesystem::is_reparse(&metadata)
    {
        return Err(format!("Refusing to clean {app_name} data: {root} is a link."));
    }
    Ok(root.to_string())
}

/// Measures the folders; `place` says where they are, for the details.
pub fn folder_analysis(folders: &[String], place: &str) -> Analysis {
    if folders.is_empty() {
        return Analysis { estimated_bytes: Some(0), details: format!("Nothing to clean in {place}.") };
    }
    let paths: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
    let size = filesystem::measure_path_set(&paths);
    let mut details = format!("{} folder(s) in {place} ({} files)", folders.len(), size.files);
    if size.unreadable > 0 {
        details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
    }
    Analysis { estimated_bytes: Some(size.bytes), details }
}

/// Empties the folders; `label` names the cache in messages, such as "the
/// NVIDIA shader cache".
pub fn folder_cleanup(folders: &[String], place: &str, label: &str) -> Result<CleanOutcome, String> {
    if folders.is_empty() {
        return Ok(CleanOutcome::skipped(&format!("Nothing to clean in {place}.")));
    }
    cleanup::measured_folder_set_deletion(folders, label, "", false)
}
