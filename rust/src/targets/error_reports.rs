//! Windows error reports target (error-reports), from
//! WindowsCleanup/ErrorReports.ps1.
//!
//! Runs Disk Cleanup's "Windows error reports and feedback diagnostics" item
//! (the "Windows Error Reporting Files" key, whose Folder value is
//! %ProgramData%\Microsoft\Windows\WER; Disk Cleanup runs its
//! "wermgr.exe -purgestores" first) through disk_cleanup.rs. These are crash
//! and problem reports Windows keeps to send to Microsoft or for
//! troubleshooting. Needs administrator rights; without them the target is
//! report-only. System memory dumps and the Feedback Hub archive are separate
//! Disk Cleanup items and are not touched.

use super::disk_cleanup::DiskCleanupTarget;
use crate::model::{Category, Risk, TargetMeta};
use crate::win;

/// %ProgramData%\Microsoft\Windows\WER.
fn report_root() -> String {
    super::join(&win::known_folder(&win::FOLDERID_PROGRAM_DATA).unwrap_or_default(), r"Microsoft\Windows\WER")
}

pub fn error_reports() -> DiskCleanupTarget {
    let meta = TargetMeta::new(
        "error-reports",
        "Windows error reports and feedback diagnostics",
        Category::Windows,
        Risk::Low,
        "Deletes the crash and problem reports Windows keeps in %ProgramData%\\Microsoft\\Windows\\WER, with Disk \
         Cleanup's own item, by running \"cleanmgr.exe /sagerun\". Reports that were not sent cannot be sent \
         afterwards. Disk Cleanup shows a small progress window. Needs administrator rights.",
    );
    let mut target = DiskCleanupTarget::new(
        meta,
        &["Windows Error Reporting Files"],
        "Windows error reports and feedback diagnostics",
    );
    target.root = Some(Box::new(report_root));
    target.empty_details = "There are no Windows error reports to clean.";
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::{CleanContext, Status, Target};
    use crate::native::{NativeRun, RunStatus};
    use crate::report::{self, AnalysisGroup};
    use crate::targets::disk_cleanup::testing::{FakeCaches, handler};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    fn setup(administrator: bool) -> (TempDir, FakeCaches, Arc<Mutex<Vec<String>>>, DiskCleanupTarget) {
        let temp = TempDir::new();
        temp.file(r"WER\ReportArchive\AppCrash_1\Report.wer", 2000);
        let cleanmgr = temp.file("cleanmgr.exe", 1);
        let wer = temp.path().join("WER");
        let caches = FakeCaches::new(vec![
            handler("Windows Defender", "", &[]),
            handler("Windows Error Reporting Files", &format!(r"{}\", wer.display()), &[]),
        ]);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let root = wer.to_string_lossy().into_owned();
        let mut target = error_reports();
        target.root = Some(Box::new(move || root.clone()));
        target.administrator = Some(administrator);
        target.cleanmgr = Some(cleanmgr);
        target.caches = Some(Box::new(caches.clone()));
        target.run = Some(Box::new(move |file, arguments| {
            recorded.lock().unwrap().push(arguments.join(" "));
            let _ = std::fs::remove_dir_all(wer.join("ReportArchive"));
            NativeRun::fake(file, arguments, RunStatus::Success, "")
        }));
        (temp, caches, calls, target)
    }

    #[test]
    fn is_report_only_without_administrator_rights() {
        let (_temp, _caches, _calls, target) = setup(false);
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert!(result.message.starts_with("Needs administrator rights"), "{}", result.message);
        assert_eq!(report::analysis_group(&result, Some(&target)), AnalysisGroup::ReportOnly);
    }

    #[test]
    fn measures_the_wer_folder_during_analysis_and_changes_nothing() {
        let (_temp, caches, calls, target) = setup(true);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(2000));
        assert!(caches.written().is_empty());
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn selects_only_the_error_reporting_item_and_removes_every_value_it_wrote() {
        let (_temp, caches, calls, target) = setup(true);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(2000));
        assert_eq!(caches.written(), ["Windows Defender=0@6100", "Windows Error Reporting Files=2@6100"]);
        assert_eq!(*calls.lock().unwrap(), ["/sagerun:6100"]);
        assert_eq!(caches.removed(), ["Windows Defender@6100", "Windows Error Reporting Files@6100"]);
    }

    #[test]
    fn is_not_found_when_disk_cleanup_has_no_error_reporting_item() {
        let (_temp, caches, _calls, target) = setup(true);
        caches.0.lock().unwrap().handlers.truncate(1);
        let detection = target.detect().unwrap();
        assert!(!detection.available);
        assert_eq!(detection.details, "Disk Cleanup has no Windows error reports and feedback diagnostics item.");
    }
}
