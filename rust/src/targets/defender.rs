//! Microsoft Defender Antivirus target (defender), from
//! WindowsCleanup/Defender.ps1.
//!
//! Defender protects its own folders, and it has no command that deletes its
//! leftover files, so Resik runs Disk Cleanup's "Microsoft Defender Antivirus"
//! item (the "Windows Defender" key, whose Folder value lists LocalCopy and
//! Support under %ProgramData%\Microsoft\Windows Defender) through
//! disk_cleanup.rs. Needs administrator rights; without them the target is
//! report-only. Definitions, the engine (Platform), scan history, and
//! quarantine are not touched; Defender manages those itself.

use super::disk_cleanup::DiskCleanupTarget;
use crate::model::{Category, Risk, TargetMeta};
use crate::win;

/// %ProgramData%\Microsoft\Windows Defender.
fn data_root() -> String {
    super::join(&win::known_folder(&win::FOLDERID_PROGRAM_DATA).unwrap_or_default(), r"Microsoft\Windows Defender")
}

pub fn defender() -> DiskCleanupTarget {
    let meta = TargetMeta::new(
        "defender",
        "Microsoft Defender Antivirus files",
        Category::Windows,
        Risk::Low,
        "Deletes the non-critical files Microsoft Defender Antivirus keeps (its Support and LocalCopy folders) with \
         Disk Cleanup's own item, by running \"cleanmgr.exe /sagerun\". Definitions, scan history, and quarantine are \
         kept. Disk Cleanup shows a small progress window. Needs administrator rights.",
    );
    let mut target = DiskCleanupTarget::new(meta, &["Windows Defender"], "Microsoft Defender Antivirus");
    target.root = Some(Box::new(data_root));
    target.empty_details = "Defender has no support files or local copies to clean.";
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
    use crate::targets::disk_cleanup::handler_folders;
    use crate::targets::disk_cleanup::testing::{FakeCaches, handler};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    struct Fixture {
        temp: TempDir,
        caches: FakeCaches,
        calls: Arc<Mutex<Vec<String>>>,
    }

    fn setup(administrator: bool) -> (Fixture, DiskCleanupTarget) {
        let temp = TempDir::new();
        temp.file(r"Defender\Support\MPLog-1.log", 3000);
        temp.file(r"Elsewhere\keep.txt", 10);
        let cleanmgr = temp.file("cleanmgr.exe", 1);
        let root = temp.path().join("Defender").to_string_lossy().into_owned();
        let support = temp.path().join(r"Defender\Support");
        let folder = format!(
            "{}|{}|{}",
            temp.path().join(r"Defender\LocalCopy").display(),
            support.display(),
            temp.path().join("Elsewhere").display()
        );
        let caches = FakeCaches::new(vec![
            handler("Temporary Files", "", &["StateFlags6100"]),
            handler("Windows Defender", &folder, &[]),
        ]);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let mut target = defender();
        target.root = Some(Box::new(move || root.clone()));
        target.administrator = Some(administrator);
        target.cleanmgr = Some(cleanmgr);
        target.caches = Some(Box::new(caches.clone()));
        target.run = Some(Box::new(move |file, arguments| {
            recorded.lock().unwrap().push(arguments.join(" "));
            let _ = std::fs::remove_file(support.join("MPLog-1.log"));
            NativeRun::fake(file, arguments, RunStatus::Success, "")
        }));
        (Fixture { temp, caches, calls }, target)
    }

    #[test]
    fn is_report_only_without_administrator_rights() {
        let (_fixture, target) = setup(false);
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert!(result.message.starts_with("Needs administrator rights"), "{}", result.message);
        assert_eq!(report::analysis_group(&result, Some(&target)), AnalysisGroup::ReportOnly);
    }

    #[test]
    fn is_not_found_when_disk_cleanup_has_no_defender_item() {
        let (fixture, target) = setup(true);
        fixture.caches.0.lock().unwrap().handlers.truncate(1);
        let detection = target.detect().unwrap();
        assert!(!detection.available);
        assert_eq!(detection.details, "Disk Cleanup has no Microsoft Defender Antivirus item.");
    }

    #[test]
    fn measures_only_real_folders_inside_defenders_data_folder_and_changes_nothing() {
        let (fixture, target) = setup(true);
        let item = fixture.caches.0.lock().unwrap().handlers[1].clone();
        let root = fixture.temp.path().join("Defender").to_string_lossy().into_owned();
        let support = fixture.temp.path().join(r"Defender\Support").to_string_lossy().into_owned();
        assert_eq!(handler_folders(&item, &root), vec![support]);

        assert_eq!(analyze_target(&target).estimated_bytes, Some(3000));
        assert!(fixture.caches.written().is_empty());
        assert!(fixture.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn selects_only_the_defender_item_runs_its_slot_and_removes_every_value_it_wrote() {
        let (fixture, target) = setup(true);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(3000));
        assert_eq!(fixture.caches.written(), ["Temporary Files=0@6101", "Windows Defender=2@6101"]);
        assert_eq!(*fixture.calls.lock().unwrap(), ["/sagerun:6101"]);
        assert_eq!(fixture.caches.removed(), ["Temporary Files@6101", "Windows Defender@6101"]);
    }

    #[test]
    fn removes_the_values_it_wrote_when_disk_cleanup_cannot_run() {
        let (fixture, mut target) = setup(true);
        target.run = Some(Box::new(|file, arguments| NativeRun::fake(file, arguments, RunStatus::StartFailed, "boom")));
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert_eq!(fixture.caches.removed(), ["Temporary Files@6101", "Windows Defender@6101"]);
    }

    #[test]
    fn removes_only_what_it_wrote_when_writing_a_value_fails() {
        let (fixture, target) = setup(true);
        fixture.caches.0.lock().unwrap().fail_on = Some("Windows Defender".to_string());
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert_eq!(result.message, "Cleanup failed: denied");
        assert!(fixture.calls.lock().unwrap().is_empty());
        assert_eq!(fixture.caches.removed(), ["Temporary Files@6101"]);
    }

    #[test]
    fn changes_nothing_if_administrator_rights_are_gone() {
        let (fixture, mut target) = setup(true);
        target.administrator = Some(false);
        assert_eq!(target.clean(&CleanContext::default()).unwrap().status, Status::Skipped);
        assert!(fixture.caches.written().is_empty());
        assert!(fixture.calls.lock().unwrap().is_empty());
    }
}
