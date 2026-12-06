//! Shared helpers for app cache targets, from AppCleanup/AppCache.ps1:
//! analysis and cleanup of a set of cache folders that belong to one app.
//!
//! Callers find the folders themselves, each checked with `is_real_folder` so
//! a link cannot redirect the deletion, and find them again in `clean` rather
//! than trusting the analysis. The folders are emptied through
//! `measured_folder_set_deletion`, which runs `path_safety_issue` on each and
//! skips files in use. When the app runs, the analysis says so and the cleanup
//! asks to close it first (process.rs).

use std::path::{Path, PathBuf};

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, CleanContext, CleanOutcome, Detection};
use crate::process::{AppControl, AppSpec};
use crate::win;

/// The app a set of folders belongs to, and how to ask to close it.
pub struct OwningApp<'a> {
    pub spec: &'a AppSpec,
    pub control: &'a AppControl,
    /// What closing the app costs the user.
    pub consequence: &'a str,
}

/// %APPDATA%.
pub fn roaming_app_data() -> String {
    win::known_folder(&win::FOLDERID_ROAMING_APP_DATA).unwrap_or_default()
}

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

/// Detected when `root` is a folder.
pub fn app_root_detection(root: &str, app_name: &str) -> Detection {
    if !Path::new(root).is_dir() {
        return Detection::missing(&format!("No {app_name} data at {root}."));
    }
    Detection { available: true, details: root.to_string() }
}

/// Measures the folders; `place` says where they are, for the details. A
/// running `app` is noted.
pub fn folder_analysis(folders: &[String], place: &str, app: Option<&OwningApp>) -> Analysis {
    if folders.is_empty() {
        return Analysis { estimated_bytes: Some(0), details: format!("Nothing to clean in {place}.") };
    }
    let paths: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
    let size = filesystem::measure_path_set(&paths);
    let mut details = format!("{} folder(s) in {place} ({} files)", folders.len(), size.files);
    if size.unreadable > 0 {
        details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
    }
    if let Some(app) = app
        && app.control.is_running(app.spec)
    {
        details.push_str(&format!(". {}", crate::process::running_note(app.spec)));
    }
    Analysis { estimated_bytes: Some(size.bytes), details }
}

/// Empties the folders (and deletes them with `remove_folder`) after asking
/// to close a running `app`; `label` names the cache in messages, such as
/// "the NVIDIA shader cache".
pub fn folder_cleanup(
    folders: &[String],
    place: &str,
    label: &str,
    app: Option<&OwningApp>,
    context: &CleanContext,
    remove_folder: bool,
) -> Result<CleanOutcome, String> {
    if folders.is_empty() {
        return Ok(CleanOutcome::skipped(&format!("Nothing to clean in {place}.")));
    }
    let mut hint = String::new();
    if let Some(app) = app {
        if let Some(refusal) = app.control.close_for_cleanup(context, app.spec, label, app.consequence) {
            return Ok(refusal);
        }
        hint = format!("Close {}, then try again.", app.spec.display_name);
    }
    cleanup::measured_folder_set_deletion(folders, label, &hint, remove_folder)
}
