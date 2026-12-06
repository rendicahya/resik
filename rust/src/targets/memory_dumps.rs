//! Memory dump targets, from WindowsCleanup/MemoryDumps.ps1.
//!
//!   memory-dumps  Disk Cleanup's own items "System error memory dump files"
//!                 (*.dmp directly in %WINDIR%, such as MEMORY.DMP) and
//!                 "System error minidump files" (*.dmp in %WINDIR%\Minidump),
//!                 run through disk_cleanup.rs. Windows writes them when it
//!                 stops with a blue screen. Needs administrator rights;
//!                 without them the target is report-only. Resik measures the
//!                 *.dmp files directly in those two folders.
//!   crash-dumps   App crash dumps Windows Error Reporting keeps in the user's
//!                 %LOCALAPPDATA%\CrashDumps, its documented default LocalDumps
//!                 folder (https://learn.microsoft.com/windows/win32/wer/collecting-user-mode-dumps).
//!                 There is no command for them, so Resik deletes the *.dmp
//!                 files directly in that folder; no administrator rights are
//!                 needed. A DumpFolder configured elsewhere is not cleaned.

use std::path::Path;

use super::disk_cleanup::DiskCleanupTarget;
use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::win;

const FILTER: &str = "*.dmp";

/// The *.dmp files directly in `windows` and in a real `windows\Minidump`;
/// links are left out.
pub fn memory_dump_files(windows: &str) -> Vec<String> {
    let mut files = Vec::new();
    for folder in [windows.to_string(), super::join(windows, "Minidump")] {
        if !filesystem::is_real_folder(&folder, windows) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if metadata.is_file() && !filesystem::is_reparse(&metadata) && crate::util::wildcard_match(FILTER, &name) {
                files.push(entry.path().to_string_lossy().into_owned());
            }
        }
    }
    files.sort();
    files
}

pub fn memory_dumps() -> DiskCleanupTarget {
    let meta = TargetMeta::new(
        "memory-dumps",
        "System memory dump files",
        Category::Windows,
        Risk::Low,
        "Deletes the memory dumps Windows writes when it stops with a blue screen (MEMORY.DMP and the Minidump \
         folder in %WINDIR%), with Disk Cleanup's own items, by running \"cleanmgr.exe /sagerun\". They are only \
         needed to find out why Windows crashed. Disk Cleanup shows a small progress window. Needs administrator \
         rights.",
    );
    let mut target = DiskCleanupTarget::new(
        meta,
        &["System error memory dump files", "System error minidump files"],
        "system memory dump",
    );
    target.measure =
        Some(Box::new(|| memory_dump_files(&win::known_folder(&win::FOLDERID_WINDOWS).unwrap_or_default())));
    target.empty_details = "There are no system memory dumps.";
    target
}

pub struct CrashDumps {
    meta: TargetMeta,
    /// %LOCALAPPDATA%, unless a test points it elsewhere.
    local_app_data: Option<String>,
}

impl Default for CrashDumps {
    fn default() -> Self {
        CrashDumps {
            meta: TargetMeta::new(
                "crash-dumps",
                "App crash dumps",
                Category::Windows,
                Risk::Low,
                "Deletes the crash dumps of apps that Windows Error Reporting saved in %LOCALAPPDATA%\\CrashDumps \
                 (*.dmp files). They are only needed to find out why an app crashed.",
            ),
            local_app_data: None,
        }
    }
}

impl CrashDumps {
    fn path(&self) -> String {
        let root = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        super::join(&root, "CrashDumps")
    }

    /// The CrashDumps folder after the safety checks; `None` when it does not
    /// exist, and an error when it is a link.
    fn checked_path(&self) -> Result<Option<String>, String> {
        let path = self.path();
        if !Path::new(&path).is_dir() {
            return Ok(None);
        }
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Refusing to clean app crash dumps: {issue}"));
        }
        let parent = Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if !filesystem::is_real_folder(&path, &parent) {
            return Err(format!("Refusing to clean app crash dumps: {path} is a link."));
        }
        Ok(Some(path))
    }
}

impl Target for CrashDumps {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let path = self.path();
        if !Path::new(&path).is_dir() {
            return Ok(Detection::missing(&format!("No crash dump folder at {path}.")));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let Some(path) = self.checked_path()? else {
            return Ok(Analysis { estimated_bytes: Some(0), details: "There are no app crash dumps.".to_string() });
        };
        let size = filesystem::measure_directory_content(Path::new(&path), FILTER);
        Ok(Analysis {
            estimated_bytes: Some(size.bytes),
            details: format!("{} ({} files)", super::join(&path, FILTER), size.files),
        })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let path = match self.checked_path()? {
            Some(path) if filesystem::measure_directory_content(Path::new(&path), FILTER).files > 0 => path,
            _ => return Ok(CleanOutcome::skipped("There are no app crash dumps; nothing to clean.")),
        };
        cleanup::measured_deletion(&path, FILTER, "A dump that is still being written is kept.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::{TempDir, junction};

    fn setup() -> (TempDir, CrashDumps) {
        let temp = TempDir::new();
        temp.file(r"CrashDumps\app.exe.1234.dmp", 800);
        temp.file(r"CrashDumps\other.exe.9.dmp", 200);
        temp.file(r"CrashDumps\readme.txt", 3);
        let target = CrashDumps { local_app_data: Some(temp.str()), ..CrashDumps::default() };
        (temp, target)
    }

    #[test]
    fn measures_and_deletes_only_the_dmp_files() {
        let (temp, target) = setup();
        assert_eq!(analyze_target(&target).estimated_bytes, Some(1000));

        let result = clean_target(&target, Some(1000), CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1000));
        let left: Vec<String> = std::fs::read_dir(temp.path().join("CrashDumps"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["readme.txt"]);
    }

    #[test]
    fn is_not_detected_without_a_crashdumps_folder() {
        let (temp, target) = setup();
        std::fs::remove_dir_all(temp.path().join("CrashDumps")).unwrap();
        assert!(analyze_target(&target).message.starts_with("Not detected: "));
    }

    #[test]
    fn refuses_a_crashdumps_folder_that_is_a_junction() {
        let (temp, target) = setup();
        std::fs::remove_dir_all(temp.path().join("CrashDumps")).unwrap();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file("precious.dmp", 50);
        junction(&temp.path().join("CrashDumps"), elsewhere.path());

        let result = clean_target(&target, None, CleanContext::default());
        assert!(
            result.message.starts_with("Cleanup failed: Refusing to clean app crash dumps: ")
                && result.message.contains("junction"),
            "{}",
            result.message
        );
        assert!(precious.exists());
    }

    mod memory_dumps {
        use super::super::*;
        use crate::analysis::analyze_target;
        use crate::cleanup::clean_target;
        use crate::model::Status;
        use crate::native::{NativeRun, RunStatus};
        use crate::targets::disk_cleanup::testing::{FakeCaches, selected, several_items};
        use crate::test_support::TempDir;

        fn setup() -> (TempDir, FakeCaches, DiskCleanupTarget) {
            let temp = TempDir::new();
            temp.file(r"Windows\MEMORY.DMP", 5000);
            temp.file(r"Windows\setup.log", 1);
            temp.file(r"Windows\Minidump\111825-1.dmp", 300);
            temp.file(r"Windows\Minidump\notes.txt", 2);
            temp.file(r"Windows\System32\deep.dmp", 70);
            let cleanmgr = temp.file("cleanmgr.exe", 1);
            let windows = temp.path().join("Windows").to_string_lossy().into_owned();
            let caches = FakeCaches::new(several_items(&windows));
            let mut target = memory_dumps();
            let measured = windows.clone();
            target.measure = Some(Box::new(move || memory_dump_files(&measured)));
            target.administrator = Some(true);
            target.cleanmgr = Some(cleanmgr);
            target.caches = Some(Box::new(caches.clone()));
            target.run = Some(Box::new(move |file, arguments| {
                for dump in memory_dump_files(&windows) {
                    std::fs::remove_file(dump).unwrap();
                }
                NativeRun::fake(file, arguments, RunStatus::Success, "")
            }));
            (temp, caches, target)
        }

        #[test]
        fn measures_only_the_dump_files_directly_in_windir_and_minidump() {
            let (_temp, caches, target) = setup();
            let result = analyze_target(&target);
            assert_eq!(result.estimated_bytes, Some(5300));
            assert!(result.message.starts_with("2 file(s) in "), "{}", result.message);
            assert!(caches.written().is_empty());
        }

        #[test]
        fn selects_both_dump_items_and_nothing_else() {
            let (temp, caches, target) = setup();
            let result = clean_target(&target, None, CleanContext::default());
            assert_eq!(result.status, Status::Success, "{}", result.message);
            assert_eq!(result.measured_bytes, Some(5300));
            assert_eq!(
                caches.written(),
                [
                    "Temporary Files=0@6100",
                    "System error memory dump files=2@6100",
                    "System error minidump files=2@6100",
                    "Previous Installations=0@6100",
                    "Temporary Setup Files=0@6100",
                    "Windows Upgrade Log Files=0@6100"
                ]
            );
            assert_eq!(caches.removed().len(), 6);
            assert!(temp.path().join(r"Windows\System32\deep.dmp").exists());
        }

        #[test]
        fn reports_nothing_to_clean_without_dump_files() {
            let (temp, _caches, target) = setup();
            std::fs::remove_file(temp.path().join(r"Windows\MEMORY.DMP")).unwrap();
            std::fs::remove_file(temp.path().join(r"Windows\Minidump\111825-1.dmp")).unwrap();
            let result = analyze_target(&target);
            assert_eq!(result.estimated_bytes, Some(0));
            assert_eq!(result.message, "There are no system memory dumps.");
        }

        #[test]
        fn is_detected_when_only_one_of_several_items_exists_and_runs_that_one() {
            let (_temp, caches, target) = setup();
            caches.0.lock().unwrap().handlers.retain(|h| h.name != "System error minidump files");
            assert_eq!(analyze_target(&target).status, Status::AnalysisOnly);
            clean_target(&target, None, CleanContext::default());
            assert_eq!(selected(&caches.written()), ["System error memory dump files"]);
        }

        #[test]
        fn is_report_only_without_administrator_rights() {
            let (_temp, _caches, mut target) = setup();
            target.administrator = Some(false);
            assert!(!target.can_clean());
            assert!(analyze_target(&target).message.starts_with("Needs administrator rights"));
        }
    }
}
