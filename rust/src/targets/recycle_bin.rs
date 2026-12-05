//! Recycle Bin target (recycle-bin), from WindowsCleanup/RecycleBin.ps1.
//!
//! Empties the Recycle Bin of every drive with Windows' documented
//! SHEmptyRecycleBinW, called exactly as PowerShell's Clear-RecycleBin -Force
//! calls it (no root, so every drive; no confirmation, progress window, or
//! sound). Analysis reads each fixed or removable drive's
//! <drive>:\$Recycle.Bin\<your SID> folder: deleted items are stored there as
//! $R... files or folders, each with a $I... file holding its original name, so
//! only names starting with "$" are counted (not desktop.ini). Only your own
//! Recycle Bin is measured and emptied. Deleted files cannot be recovered
//! afterwards, so the target is High risk and is never chosen by --all or
//! "select all".

use std::path::Path;

use crate::cleanup;
use crate::filesystem::{self, Size};
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::win;

type Emptier = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// The fields other than `meta` are `None` outside tests.
pub struct RecycleBin {
    meta: TargetMeta,
    folders: Option<Vec<String>>,
    empty: Option<Emptier>,
}

impl Default for RecycleBin {
    fn default() -> Self {
        RecycleBin {
            meta: TargetMeta::new(
                "recycle-bin",
                "Recycle Bin",
                Category::Windows,
                Risk::High,
                "Empties your Recycle Bin on every drive. The deleted files in it are gone for good and cannot be \
                 restored. Never chosen by --all or \"select all\".",
            )
            .explicit_only(),
            folders: None,
            empty: None,
        }
    }
}

impl RecycleBin {
    /// <drive>:\$Recycle.Bin\<SID> for each ready fixed or removable drive
    /// that has one.
    fn folders(&self) -> Vec<String> {
        if let Some(folders) = &self.folders {
            return folders.clone();
        }
        let Some(sid) = win::current_user_sid() else { return Vec::new() };
        win::local_drive_roots()
            .into_iter()
            .map(|root| format!(r"{root}$Recycle.Bin\{sid}"))
            .filter(|folder| Path::new(folder).is_dir())
            .collect()
    }

    fn measure(&self) -> Size {
        let mut size = Size::default();
        for folder in self.folders() {
            size.add(filesystem::measure_directory_content(Path::new(&folder), "$*"));
        }
        size
    }

    fn empty(&self) -> Result<(), String> {
        if let Some(empty) = &self.empty {
            return empty();
        }
        let hr = win::empty_recycle_bin();
        if hr < 0 { Err(format!("SHEmptyRecycleBin failed with error 0x{:08X}.", hr as u32)) } else { Ok(()) }
    }
}

impl Target for RecycleBin {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let size = self.measure();
        let mut details =
            format!("{} file(s) in your Recycle Bin; they cannot be recovered after cleaning", size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let before = self.measure();
        if before.files == 0 {
            return Ok(CleanOutcome::skipped("The Recycle Bin is already empty."));
        }
        // Free space is read on the system drive only; items on other drives
        // are counted in the measured reduction.
        let free_at = format!(r"{}\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string()));
        let free_before = win::free_space(&free_at);
        println!("Running: SHEmptyRecycleBin (every drive)");
        let failure = self.empty().err();
        let after = self.measure();
        let free_after = win::free_space(&free_at);

        let (status, details) = if after.files == 0 {
            (Status::Success, "Emptied the Recycle Bin.".to_string())
        } else {
            let status = if after.files < before.files { Status::PartialSuccess } else { Status::Failed };
            let mut details = format!("{} file(s) are still in the Recycle Bin", after.files);
            if let Some(failure) = failure {
                details.push_str(&format!(": {failure}"));
            }
            (status, details)
        };
        Ok(CleanOutcome {
            status,
            details,
            measured_bytes: cleanup::reduction(&before, &after),
            free_space_change_bytes: cleanup::change(free_before, free_after),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::selection;
    use crate::test_support::TempDir;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn setup() -> (TempDir, Arc<AtomicUsize>, RecycleBin) {
        let bin = TempDir::new();
        bin.file("$IABC123.txt", 100);
        bin.file("$RABC123.txt", 900);
        bin.file(r"$RDEF456\inner.bin", 1000);
        bin.file("desktop.ini", 50);
        let cleared = Arc::new(AtomicUsize::new(0));
        let (path, count) = (bin.path().to_path_buf(), cleared.clone());
        let target = RecycleBin {
            folders: Some(vec![bin.str()]),
            empty: Some(Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
                remove_deleted_items(&path);
                Ok(())
            })),
            ..RecycleBin::default()
        };
        (bin, cleared, target)
    }

    fn remove_deleted_items(bin: &Path) {
        for entry in std::fs::read_dir(bin).unwrap().flatten() {
            if entry.file_name().to_string_lossy().starts_with('$') {
                let path = entry.path();
                if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }.unwrap();
            }
        }
    }

    #[test]
    fn is_never_chosen_by_all() {
        let target = RecycleBin::default();
        assert_eq!(target.meta().risk, Risk::High);
        assert!(target.meta().explicit_only);
        let targets: Vec<Box<dyn Target>> = vec![Box::new(target)];
        assert!(selection::resolve(&targets, true, None).unwrap().is_empty());
    }

    #[test]
    fn measures_deleted_items_but_not_desktop_ini_without_emptying_the_bin() {
        let (_bin, cleared, target) = setup();
        assert_eq!(analyze_target(&target).estimated_bytes, Some(2000));
        assert_eq!(cleared.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn empties_the_bin_and_measures_the_result() {
        let (_bin, cleared, target) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(2000));
        assert_eq!(cleared.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn does_nothing_when_the_bin_is_already_empty() {
        let (bin, cleared, target) = setup();
        remove_deleted_items(bin.path());
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert_eq!(cleared.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reports_a_failure_when_nothing_was_removed() {
        let (_bin, _cleared, target) = setup();
        let target = RecycleBin { empty: Some(Box::new(|| Err("Access is denied.".to_string()))), ..target };
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert_eq!(result.message, "3 file(s) are still in the Recycle Bin: Access is denied.");
    }

    #[test]
    fn finds_only_the_current_users_bin_folders() {
        let sid = win::current_user_sid().unwrap();
        for folder in RecycleBin::default().folders() {
            assert!(folder.ends_with(&format!(r"\$Recycle.Bin\{sid}")), "{folder}");
        }
    }
}
