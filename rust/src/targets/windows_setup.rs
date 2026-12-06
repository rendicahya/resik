//! Previous Windows installation and Windows setup leftovers, from
//! WindowsCleanup/WindowsSetup.ps1.
//!
//! Both run Disk Cleanup's own items through disk_cleanup.rs (handler
//! setupcln.dll, Windows 10 and 11):
//!   windows-old          "Previous Installations", shown as "Previous Windows
//!                        installation(s)": the Windows.old folder a feature
//!                        update or reinstall leaves on the system drive.
//!                        Afterwards Windows can no longer go back to the
//!                        previous version, and files left in Windows.old are
//!                        gone, so the target is High risk and explicit-only.
//!                        Resik measures %SystemDrive%\Windows.old only.
//!   windows-setup-files  "Temporary Setup Files", shown as "Temporary Windows
//!                        installation files", and "Windows Upgrade Log Files".
//!                        Windows does not say which folders these items clean,
//!                        so no estimate is shown; the result is the change in
//!                        free space on the system drive.
//! Both need administrator rights; without them the targets are report-only.

use std::path::Path;

use super::disk_cleanup::DiskCleanupTarget;
use crate::filesystem;
use crate::model::{Category, Risk, TargetMeta};

/// `path` (Windows.old) when it is a real folder (not a link), else nothing.
pub fn previous_windows_paths(path: &str) -> Vec<String> {
    let parent = Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if filesystem::is_real_folder(path, &parent) { vec![path.to_string()] } else { Vec::new() }
}

fn system_windows_old() -> String {
    format!(r"{}\Windows.old", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string()))
}

pub fn windows_old() -> DiskCleanupTarget {
    let meta = TargetMeta::new(
        "windows-old",
        "Previous Windows installation (Windows.old)",
        Category::Windows,
        Risk::High,
        "Deletes the previous Windows installation that a feature update or reinstall kept in Windows.old, with \
         Disk Cleanup's own item, by running \"cleanmgr.exe /sagerun\". Afterwards you can no longer go back to the \
         previous version of Windows, and any of your files still in Windows.old are deleted. Never chosen by --all \
         or \"select all\". Needs administrator rights.",
    )
    .explicit_only();
    let mut target = DiskCleanupTarget::new(meta, &["Previous Installations"], "previous Windows installation");
    target.measure = Some(Box::new(|| previous_windows_paths(&system_windows_old())));
    target.empty_details = "There is no previous Windows installation.";
    target
}

pub fn windows_setup_files() -> DiskCleanupTarget {
    let meta = TargetMeta::new(
        "windows-setup-files",
        "Temporary Windows installation files and upgrade logs",
        Category::Windows,
        Risk::Low,
        "Deletes the files Windows setup left after installing or upgrading Windows, and the upgrade logs, with \
         Disk Cleanup's own items, by running \"cleanmgr.exe /sagerun\". The logs only help when troubleshooting a \
         failed upgrade. Windows does not say which files these items delete, so the result is the change in free \
         space. Disk Cleanup shows a small progress window. Needs administrator rights.",
    );
    let mut target =
        DiskCleanupTarget::new(meta, &["Temporary Setup Files", "Windows Upgrade Log Files"], "Windows setup files");
    target.empty_details = "There are no Windows setup files to clean.";
    target.unmeasured_details = Some(
        "Windows does not say which files these items delete, so the size is shown only after cleaning, as the \
         change in free space",
    );
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::{CleanContext, Status, Target};
    use crate::native::{NativeRun, RunStatus};
    use crate::targets::disk_cleanup::testing::{FakeCaches, selected, several_items};
    use crate::test_support::{TempDir, junction};

    fn prepare(mut target: DiskCleanupTarget, temp: &TempDir) -> (FakeCaches, DiskCleanupTarget) {
        let cleanmgr = temp.file("cleanmgr.exe", 1);
        let windows = temp.path().join("Windows").to_string_lossy().into_owned();
        let old = temp.path().join(r"drive\Windows.old");
        let caches = FakeCaches::new(several_items(&windows));
        target.administrator = Some(true);
        target.cleanmgr = Some(cleanmgr);
        target.caches = Some(Box::new(caches.clone()));
        target.run = Some(Box::new(move |file, arguments| {
            if old.is_dir() {
                std::fs::remove_dir_all(&old).unwrap();
            }
            NativeRun::fake(file, arguments, RunStatus::Success, "")
        }));
        (caches, target)
    }

    fn windows_old_in(temp: &TempDir) -> (FakeCaches, DiskCleanupTarget) {
        let old = temp.path().join(r"drive\Windows.old").to_string_lossy().into_owned();
        let mut target = windows_old();
        target.measure = Some(Box::new(move || previous_windows_paths(&old)));
        prepare(target, temp)
    }

    #[test]
    fn windows_old_is_high_risk_explicit_only_and_measures_windows_old() {
        let temp = TempDir::new();
        temp.file(r"drive\Windows.old\Windows\System32\a.dll", 9000);
        let (caches, target) = windows_old_in(&temp);
        assert_eq!(target.meta().risk, Risk::High);
        assert!(target.meta().explicit_only);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(9000));

        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.measured_bytes, Some(9000));
        assert_eq!(selected(&caches.written()), ["Previous Installations"]);
    }

    #[test]
    fn windows_old_does_not_measure_a_windows_old_that_is_a_junction() {
        let temp = TempDir::new();
        let elsewhere = TempDir::new();
        elsewhere.file("x", 50);
        temp.dir("drive");
        junction(&temp.path().join(r"drive\Windows.old"), elsewhere.path());
        let (_caches, target) = windows_old_in(&temp);
        assert_eq!(analyze_target(&target).message, "There is no previous Windows installation.");
        std::fs::remove_dir(temp.path().join(r"drive\Windows.old")).unwrap();
    }

    #[test]
    fn windows_setup_files_gives_no_estimate_and_selects_both_setup_items() {
        let temp = TempDir::new();
        let (caches, target) = prepare(windows_setup_files(), &temp);
        let analysis = analyze_target(&target);
        assert_eq!(analysis.status, Status::AnalysisOnly);
        assert_eq!(analysis.estimated_bytes, None);

        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, None);
        assert_eq!(selected(&caches.written()), ["Temporary Setup Files", "Windows Upgrade Log Files"]);
    }

    #[test]
    fn both_are_report_only_without_administrator_rights() {
        let temp = TempDir::new();
        for target in [windows_old(), windows_setup_files()] {
            let (_caches, mut target) = prepare(target, &temp);
            target.administrator = Some(false);
            assert!(!target.can_clean());
            assert!(analyze_target(&target).message.starts_with("Needs administrator rights"));
        }
    }
}
