//! Windows Update cleanup target (windows-update), from
//! WindowsCleanup/WindowsUpdate.ps1
//! (https://learn.microsoft.com/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder).
//!
//! Uses Windows' own servicing tool:
//!   Dism.exe /Online /Cleanup-Image /StartComponentCleanup
//! which removes the component-store copies of updates that newer updates have
//! replaced; Disk Cleanup's "Windows Update Cleanup" does the same. /ResetBase
//! is never passed, so installed updates can still be uninstalled. DISM needs
//! administrator rights and Resik never elevates, so without them the target
//! is report-only. DISM has no preview of what it will remove (the read-only
//! /AnalyzeComponentStore takes minutes and its output is localized), so no
//! estimate is shown; the result is measured as the change in free space on the
//! system drive. SoftwareDistribution\Download is not touched. Dism.exe is
//! taken from System32; resik.exe is a 64-bit program, so that is the 64-bit
//! DISM (the PowerShell version needs Sysnative for a 32-bit PowerShell).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::win;

pub const ARGUMENTS: [&str; 3] = ["/Online", "/Cleanup-Image", "/StartComponentCleanup"];

type Runner = Box<dyn Fn(&Path, &[&str]) -> CleanOutcome + Send + Sync>;

/// The fields other than `meta` are `None` outside tests.
pub struct WindowsUpdate {
    meta: TargetMeta,
    dism: Option<PathBuf>,
    administrator: Option<bool>,
    run: Option<Runner>,
}

impl Default for WindowsUpdate {
    fn default() -> Self {
        WindowsUpdate {
            meta: TargetMeta::new(
                "windows-update",
                "Windows Update cleanup",
                Category::Windows,
                Risk::Medium,
                "Removes old copies of Windows components that newer updates replaced, by running \
                 \"Dism.exe /Online /Cleanup-Image /StartComponentCleanup\". Installed updates can still be \
                 uninstalled. Needs administrator rights.",
            )
            .list_first(),
            dism: None,
            administrator: None,
            run: None,
        }
    }
}

impl WindowsUpdate {
    fn dism(&self) -> PathBuf {
        self.dism.clone().unwrap_or_else(|| Path::new(&win::system_folder()).join("Dism.exe"))
    }

    fn is_administrator(&self) -> bool {
        self.administrator.unwrap_or_else(win::is_administrator)
    }
}

impl Target for WindowsUpdate {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let dism = self.dism();
        if !dism.is_file() {
            return Ok(Detection::missing(&format!("Dism.exe was not found at {}.", dism.display())));
        }
        Ok(Detection { available: true, details: dism.to_string_lossy().into_owned() })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let details = if self.is_administrator() {
            "Windows decides what to remove, so the size cannot be previewed. It can take 10 minutes or more."
        } else {
            "Needs administrator rights. To clean it, run Resik in a terminal opened with \"Run as administrator\"."
        };
        Ok(Analysis { estimated_bytes: None, details: details.to_string() })
    }

    /// Without administrator rights the target is report-only, with the
    /// reason in its analysis, instead of failing during cleanup.
    fn can_clean(&self) -> bool {
        self.is_administrator()
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        if !self.is_administrator() {
            return Ok(CleanOutcome::skipped("Needs administrator rights; nothing was changed."));
        }
        let dism = self.dism();
        if !dism.is_file() {
            return Err(format!("Dism.exe was not found at {}.", dism.display()));
        }
        if let Some(run) = &self.run {
            return Ok(run(&dism, &ARGUMENTS));
        }
        let mut command = MeasuredCommand::new(&dism, &ARGUMENTS);
        command.free_space_path =
            Some(format!(r"{}\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string())));
        command.timeout = Duration::from_secs(7200);
        Ok(command.run())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::report;
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    type Calls = Arc<Mutex<Vec<Vec<String>>>>;

    fn setup(administrator: bool) -> (TempDir, Calls, WindowsUpdate) {
        let temp = TempDir::new();
        let dism = temp.file("Dism.exe", 1);
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let target = WindowsUpdate {
            dism: Some(dism),
            administrator: Some(administrator),
            run: Some(Box::new(move |_, arguments| {
                recorded.lock().unwrap().push(arguments.iter().map(|a| a.to_string()).collect());
                CleanOutcome {
                    status: Status::Success,
                    details: "Ran: Dism.exe".to_string(),
                    measured_bytes: None,
                    free_space_change_bytes: Some(0),
                }
            })),
            ..WindowsUpdate::default()
        };
        (temp, calls, target)
    }

    #[test]
    fn is_report_only_without_administrator_rights() {
        let (_temp, _calls, target) = setup(false);
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert!(result.message.starts_with("Needs administrator rights"), "{}", result.message);
        assert_eq!(report::analysis_group(&result, Some(&target)), report::AnalysisGroup::ReportOnly);
    }

    #[test]
    fn runs_no_dism_command_during_analysis() {
        let (_temp, calls, target) = setup(true);
        let result = analyze_target(&target);
        assert_eq!(result.estimated_bytes, None);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn runs_dism_component_cleanup_without_reset_base_when_elevated() {
        let (_temp, calls, target) = setup(true);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success);
        assert_eq!(*calls.lock().unwrap(), vec![vec!["/Online", "/Cleanup-Image", "/StartComponentCleanup"]]);
    }

    #[test]
    fn skips_cleanup_if_administrator_rights_are_gone() {
        let (_temp, calls, target) = setup(false);
        assert_eq!(target.clean(&CleanContext::default()).unwrap().status, Status::Skipped);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn is_listed_first() {
        assert!(WindowsUpdate::default().meta().list_first);
    }
}
