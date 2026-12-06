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
use crate::model::{Analysis, CleanContext, CleanOutcome, Detection, Target, TargetMeta};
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

/// The folders directly in `root`, sorted by name (links included; callers
/// pass them through `existing_folders`, which leaves links out).
pub fn subfolders(root: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut found: Vec<(String, String)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()))
        .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path().to_string_lossy().into_owned()))
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// A Firefox-style profile folder's caches: cache2 and startupCache in each
/// folder directly in `root`.
pub fn profile_caches(root: &str) -> Vec<String> {
    subfolders(root)
        .iter()
        .flat_map(|profile| [super::join(profile, "cache2"), super::join(profile, "startupCache")])
        .collect()
}

/// An app's cache folders in one folder under %LOCALAPPDATA%: the target
/// pattern of Firefox.ps1, Zotero.ps1, and NetBeans.ps1. `candidates` lists
/// the folders in the checked root; those that are real folders inside it
/// are emptied (and deleted with `remove_folder`) after asking to close a
/// running app.
pub struct AppFolderTarget {
    pub(super) meta: TargetMeta,
    /// The root, relative to %LOCALAPPDATA%.
    pub(super) relative_root: &'static str,
    pub(super) app_name: &'static str,
    pub(super) label: &'static str,
    pub(super) consequence: &'static str,
    pub(super) app: AppSpec,
    pub(super) candidates: fn(&str) -> Vec<String>,
    pub(super) remove_folder: bool,
    /// %LOCALAPPDATA%, unless a test points it elsewhere.
    pub(super) local_app_data: Option<String>,
    pub(super) apps: AppControl,
}

impl AppFolderTarget {
    fn root(&self) -> String {
        let local = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        super::join(&local, self.relative_root)
    }

    /// Found again on every call rather than trusting the analysis.
    fn folders(&self) -> Result<Vec<String>, String> {
        let root = checked_app_root(&self.root(), self.app_name)?;
        Ok(existing_folders(&(self.candidates)(&root), &root))
    }

    fn owning_app(&self) -> OwningApp<'_> {
        OwningApp { spec: &self.app, control: &self.apps, consequence: self.consequence }
    }
}

impl Target for AppFolderTarget {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(app_root_detection(&self.root(), self.app_name))
    }

    fn analyze(&self) -> Result<Analysis, String> {
        Ok(folder_analysis(&self.folders()?, &self.root(), Some(&self.owning_app())))
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        let folders = self.folders()?;
        folder_cleanup(&folders, &self.root(), self.label, Some(&self.owning_app()), context, self.remove_folder)
    }
}
