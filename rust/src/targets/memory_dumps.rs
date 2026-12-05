//! App crash dumps target (crash-dumps), from WindowsCleanup/MemoryDumps.ps1.
//!
//! Windows Error Reporting keeps app crash dumps in the user's
//! %LOCALAPPDATA%\CrashDumps, its documented default LocalDumps folder
//! (https://learn.microsoft.com/windows/win32/wer/collecting-user-mode-dumps).
//! There is no command for them, so Resik deletes the *.dmp files directly in
//! that folder; no administrator rights are needed. A DumpFolder configured
//! elsewhere is not cleaned. The memory-dumps target of the same PowerShell
//! file runs Disk Cleanup and is ported with the other Disk Cleanup targets.

use std::path::Path;

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

const FILTER: &str = "*.dmp";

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
}
