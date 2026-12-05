//! Screenshots target (screenshots), from WindowsCleanup/Screenshots.ps1.
//!
//! Windows saves Win+PrtScn and Snipping Tool screenshots in the Screenshots
//! known folder (FOLDERID_Screenshots, by default Pictures\Screenshots, the
//! folder shell:Screenshots opens). Resik asks Windows for it, so a folder
//! moved in its Properties dialog is followed. There is no command for this,
//! so Resik deletes the image files directly inside that folder itself;
//! subfolders, links, desktop.ini, and other files are kept.
//! Screenshots are your own files, not a cache: nothing recreates them and
//! they do not go to the Recycle Bin, so the target is High risk and is never
//! chosen by --all or "select all". A folder inside OneDrive is report-only,
//! because deleting there also deletes the copies in the cloud.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::util::{eq_ignore_case, full_path, io_reason, is_drive_path, starts_with_ignore_case};
use crate::win;

const EXTENSIONS: [&str; 5] = [".png", ".jpg", ".jpeg", ".gif", ".bmp"];

/// The fields other than `meta` are `None` outside tests.
pub struct Screenshots {
    meta: TargetMeta,
    /// The Screenshots folder; `Some(None)` when Windows has none.
    folder: Option<Option<String>>,
    one_drive: Option<Vec<String>>,
}

impl Default for Screenshots {
    fn default() -> Self {
        Screenshots {
            meta: TargetMeta::new(
                "screenshots",
                "Screenshots",
                Category::Windows,
                Risk::High,
                "Permanently deletes the screenshots (PNG, JPEG, GIF, BMP) in your Screenshots folder. They are your \
                 own files, are not moved to the Recycle Bin, and cannot be restored. Subfolders and other files are \
                 kept. Never chosen by --all or \"select all\".",
            )
            .explicit_only(),
            folder: None,
            one_drive: None,
        }
    }
}

/// The image files directly inside `path`, with their sizes. Links are left
/// out, so a link is neither measured nor deleted.
fn screenshot_files(path: &str) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = fs::read_dir(path) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            // DirEntry::metadata does not follow links on Windows.
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() || filesystem::is_reparse(&metadata) {
                return None;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            EXTENSIONS.iter().any(|ext| name.ends_with(ext)).then(|| (entry.path(), metadata.len()))
        })
        .collect()
}

fn measure(path: &str) -> (u64, u64) {
    let files = screenshot_files(path);
    (files.iter().map(|(_, len)| len).sum(), files.len() as u64)
}

/// Deletes the screenshot files in `path`; returns the files that could not
/// be deleted, with the reason.
fn remove_screenshot_files(path: &str) -> Result<Vec<String>, String> {
    if let Some(issue) = filesystem::safety_issue(path) {
        return Err(format!("Refusing to delete: {issue}"));
    }
    let mut errors = Vec::new();
    for (file, _) in screenshot_files(path) {
        let result = fs::metadata(&file).and_then(|metadata| {
            let mut permissions = metadata.permissions();
            if permissions.readonly() {
                #[allow(clippy::permissions_set_readonly_false)] // Windows only: clears the read-only attribute.
                permissions.set_readonly(false);
                fs::set_permissions(&file, permissions)?;
            }
            fs::remove_file(&file)
        });
        if let Err(error) = result {
            errors.push(format!("{}: {}", file.display(), io_reason(&error)));
        }
    }
    Ok(errors)
}

impl Screenshots {
    fn folder(&self) -> Option<String> {
        match &self.folder {
            Some(folder) => folder.clone(),
            None => win::known_folder(&win::FOLDERID_SCREENSHOTS),
        }
    }

    /// The OneDrive folders the OneDrive client publishes in the environment.
    fn one_drive_folders(&self) -> Vec<String> {
        if let Some(folders) = &self.one_drive {
            return folders.clone();
        }
        ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .filter(|path| is_drive_path(path))
            .filter_map(|path| full_path(&path))
            .map(|path| path.trim_end_matches('\\').to_string())
            .collect()
    }

    fn in_one_drive(&self, path: &str) -> bool {
        // Anything else is rejected later by the path safety check.
        let Some(full) = is_drive_path(path).then(|| full_path(path)).flatten() else { return false };
        let full = full.trim_end_matches('\\');
        self.one_drive_folders().iter().any(|one_drive| {
            eq_ignore_case(full, one_drive) || starts_with_ignore_case(full, &format!("{one_drive}\\"))
        })
    }

    fn checked_folder(&self) -> Result<String, String> {
        let path = self.folder().unwrap_or_default();
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Refusing to clean the Screenshots folder: {issue}"));
        }
        Ok(path)
    }
}

impl Target for Screenshots {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        match self.folder() {
            Some(path) if Path::new(&path).is_dir() => Ok(Detection::found()),
            _ => Ok(Detection::missing("No Screenshots folder.")),
        }
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let path = self.checked_folder()?;
        let (bytes, files) = measure(&path);
        let details = if self.in_one_drive(&path) {
            format!(
                "{path} is in OneDrive, so deleting would also delete the copies in the cloud; Resik leaves it alone"
            )
        } else {
            format!("{path} ({files} screenshots; they cannot be recovered after cleaning)")
        };
        Ok(Analysis { estimated_bytes: Some(bytes), details })
    }

    /// A folder inside OneDrive is report-only, with the reason in the
    /// analysis.
    fn can_clean(&self) -> bool {
        !self.folder().is_some_and(|path| self.in_one_drive(&path))
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let path = self.checked_folder()?;
        if self.in_one_drive(&path) {
            return Ok(CleanOutcome::skipped(&format!("{path} is in OneDrive; nothing was deleted.")));
        }
        let (before_bytes, before_files) = measure(&path);
        if before_files == 0 {
            return Ok(CleanOutcome::skipped(&format!("No screenshots in {path}; nothing to clean.")));
        }
        println!("Deleting: screenshots ({}) in {path}", EXTENSIONS.join(", "));
        let free_before = win::free_space(&path);
        let errors = remove_screenshot_files(&path)?;
        let (after_bytes, after_files) = measure(&path);
        let free_after = win::free_space(&path);

        let removed = before_files.saturating_sub(after_files);
        let (status, details) = if errors.is_empty() {
            (Status::Success, format!("Deleted {removed} screenshot(s) in {path}"))
        } else {
            (
                if removed > 0 { Status::PartialSuccess } else { Status::Failed },
                format!(
                    "Deleted {removed} screenshot(s) in {path}; {} could not be deleted, for example {}",
                    errors.len(),
                    errors[0]
                ),
            )
        };
        Ok(CleanOutcome {
            status,
            details,
            measured_bytes: Some(cleanup::signed(before_bytes) - cleanup::signed(after_bytes)),
            free_space_change_bytes: cleanup::change(free_before, free_after),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::report::{AnalysisGroup, analysis_group};
    use crate::selection;
    use crate::test_support::TempDir;

    struct Setup {
        base: TempDir,
        shots: PathBuf,
    }

    impl Setup {
        fn new() -> Self {
            let base = TempDir::new();
            base.file(r"Screenshots\Screenshot 1.png", 700);
            base.file(r"Screenshots\Screenshot 2.JPG", 300);
            base.file(r"Screenshots\desktop.ini", 50);
            base.file(r"Screenshots\notes.txt", 40);
            base.file(r"Screenshots\Album\kept.png", 900);
            let shots = base.path().join("Screenshots");
            Setup { base, shots }
        }

        fn target(&self) -> Screenshots {
            Screenshots {
                folder: Some(Some(self.shots.to_string_lossy().into_owned())),
                one_drive: Some(Vec::new()),
                ..Screenshots::default()
            }
        }
    }

    fn clean(target: &Screenshots) -> crate::model::TargetResult {
        clean_target(target, None, CleanContext::default())
    }

    #[test]
    fn is_never_chosen_by_all() {
        let target = Screenshots::default();
        assert_eq!(target.meta().risk, Risk::High);
        assert!(target.meta().explicit_only);
        let targets: Vec<Box<dyn Target>> = vec![Box::new(target)];
        assert!(selection::resolve(&targets, true, None).unwrap().is_empty());
    }

    #[test]
    fn is_not_detected_without_a_screenshots_folder() {
        let setup = Setup::new();
        let target = Screenshots { folder: Some(None), ..setup.target() };
        assert_eq!(analyze_target(&target).message, "Not detected: No Screenshots folder.");
    }

    #[test]
    fn measures_only_images_directly_in_the_folder_without_deleting_them() {
        let setup = Setup::new();
        let result = analyze_target(&setup.target());
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(1000));
        assert!(setup.shots.join("Screenshot 1.png").exists());
    }

    #[test]
    fn deletes_the_images_and_keeps_subfolders_and_other_files() {
        let setup = Setup::new();
        let result = clean(&setup.target());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1000));
        let mut left: Vec<String> = fs::read_dir(&setup.shots)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["Album", "desktop.ini", "notes.txt"]);
        assert!(setup.shots.join(r"Album\kept.png").exists());
    }

    #[test]
    fn does_not_delete_a_linked_file_or_what_it_points_to() {
        let setup = Setup::new();
        let outside = TempDir::new();
        let real = outside.file("real.png", 10);
        let link = setup.shots.join("link.png");
        if std::os::windows::fs::symlink_file(&real, &link).is_err() {
            return; // Creating symbolic links needs Developer Mode or administrator rights.
        }
        clean(&setup.target());
        assert!(fs::symlink_metadata(&link).is_ok());
        assert!(real.exists());
    }

    #[test]
    fn reports_partial_success_when_a_screenshot_is_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let setup = Setup::new();
        let handle =
            fs::OpenOptions::new().read(true).share_mode(0).open(setup.shots.join("Screenshot 1.png")).unwrap();
        let result = clean(&setup.target());
        drop(handle);
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(result.measured_bytes, Some(300));
        assert!(result.message.contains("1 could not be deleted"), "{}", result.message);
        assert!(result.message.contains("Screenshot 1.png: "), "{}", result.message);
    }

    #[test]
    fn skips_when_there_are_no_screenshots() {
        let setup = Setup::new();
        fs::remove_file(setup.shots.join("Screenshot 1.png")).unwrap();
        fs::remove_file(setup.shots.join("Screenshot 2.JPG")).unwrap();
        assert_eq!(clean(&setup.target()).status, Status::Skipped);
    }

    #[test]
    fn refuses_a_protected_folder() {
        let setup = Setup::new();
        let target = Screenshots { folder: Some(win::known_folder(&win::FOLDERID_PICTURES)), ..setup.target() };
        let result = clean(&target);
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("protected location"), "{}", result.message);
    }

    #[test]
    fn is_report_only_inside_onedrive() {
        let setup = Setup::new();
        let target = Screenshots { one_drive: Some(vec![setup.base.str()]), ..setup.target() };
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert!(result.message.contains("is in OneDrive"), "{}", result.message);
        assert_eq!(analysis_group(&result, Some(&target)), AnalysisGroup::ReportOnly);
    }

    #[test]
    fn skips_cleanup_if_the_folder_has_moved_into_onedrive_since_analysis() {
        let setup = Setup::new();
        let target = Screenshots { one_drive: Some(vec![setup.base.str()]), ..setup.target() };
        let outcome = target.clean(&CleanContext::default()).unwrap();
        assert_eq!(outcome.status, Status::Skipped);
        assert!(setup.shots.join("Screenshot 1.png").exists());
    }
}
