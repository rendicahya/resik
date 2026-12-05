//! Windows log files target (windows-logs), from WindowsCleanup/WindowsLogs.ps1.
//!
//! Windows has no command for removing its old logs, so Resik deletes files
//! itself, only these, all in %WINDIR%\Logs:
//!   CBS\CbsPersist_*.log, CbsPersist_*.cab   CBS.log after Windows rotated it
//!                                             (older than 1 day); the current
//!                                             CBS.log is kept
//!   DISM\*.log, *.bak                         older than 7 days
//!   WindowsUpdate\*.etl                       older than 7 days
//! These are only diagnostic history; Windows writes new ones. Other folders
//! (MeasuredBoot, which Windows uses for device health checks, among them) are
//! not touched. Deleting needs administrator rights: without them the target is
//! report-only, like windows-update, and Resik never elevates itself.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::cleanup::{self, AgedFileLocation};
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::win;

/// The fields other than `meta` are `None` outside tests.
pub struct WindowsLogs {
    meta: TargetMeta,
    /// %WINDIR%\Logs.
    root: Option<String>,
    administrator: Option<bool>,
}

impl Default for WindowsLogs {
    fn default() -> Self {
        WindowsLogs {
            meta: TargetMeta::new(
                "windows-logs",
                "Windows log files",
                Category::Windows,
                Risk::Low,
                "Deletes old Windows servicing and update logs in %WINDIR%\\Logs: rotated CBS logs (CbsPersist_*), \
                 and DISM logs and Windows Update traces older than 7 days. They are only troubleshooting history; \
                 current logs are kept. Needs administrator rights.",
            ),
            root: None,
            administrator: None,
        }
    }
}

impl WindowsLogs {
    fn root(&self) -> String {
        self.root
            .clone()
            .unwrap_or_else(|| super::join(&win::known_folder(&win::FOLDERID_WINDOWS).unwrap_or_default(), "Logs"))
    }

    fn is_administrator(&self) -> bool {
        self.administrator.unwrap_or_else(win::is_administrator)
    }

    fn locations(&self) -> Result<Vec<AgedFileLocation>, String> {
        let root = self.root();
        if let Some(issue) = filesystem::safety_issue(&root) {
            return Err(format!("Refusing to clean Windows logs: {issue}"));
        }
        let now = SystemTime::now();
        let days = |n: u64| now - Duration::from_secs(n * 86_400);
        let places: [(&str, &[&str], SystemTime); 3] = [
            ("CBS", &["CbsPersist_*.log", "CbsPersist_*.cab"], days(1)),
            ("DISM", &["*.log", "*.bak"], days(7)),
            ("WindowsUpdate", &["*.etl"], days(7)),
        ];
        Ok(places
            .into_iter()
            .map(|(name, include, before)| (super::join(&root, name), include, before))
            .filter(|(path, _, _)| filesystem::is_real_folder(path, &root))
            .map(|(path, include, before)| AgedFileLocation {
                path,
                before,
                include: include.iter().map(|s| s.to_string()).collect(),
                recurse: false,
                prune_folders: false,
                allow_protected_root: false,
            })
            .collect())
    }
}

impl Target for WindowsLogs {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let root = self.root();
        if !Path::new(&root).is_dir() {
            return Ok(Detection::missing(&format!("No Windows log folder at {root}.")));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let locations = self.locations()?;
        let root = self.root();
        if locations.is_empty() {
            return Ok(Analysis { estimated_bytes: Some(0), details: format!("No old logs in {root}.") });
        }
        let size = cleanup::measure_aged_locations(&locations);
        let mut details = format!("{} old log file(s) in {root} (CBS, DISM, WindowsUpdate)", size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        if !self.is_administrator() {
            details.push_str(
                ". Needs administrator rights. To clean it, run Resik in a terminal opened with \"Run as administrator\"",
            );
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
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
        let locations = self.locations()?;
        if locations.is_empty() {
            return Ok(CleanOutcome::skipped("No old Windows logs; nothing to clean."));
        }
        cleanup::measured_aged_deletion(&locations, "the Windows logs", "Windows was still writing them.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::{TempDir, set_age};

    fn setup() -> (TempDir, WindowsLogs) {
        let temp = TempDir::new();
        let aged = |relative: &str, size: usize, days: i64| set_age(&temp.file(relative, size), days);
        aged(r"CBS\CbsPersist_20261110160005.log", 3000, 7);
        aged(r"CBS\CbsPersist_20261001000000.cab", 2000, 40);
        aged(r"CBS\CbsPersist_20261117000000.log", 111, 0);
        aged(r"CBS\CBS.log", 222, 0);
        aged(r"CBS\FilterList.log", 5, 30);
        aged(r"DISM\dism.log.bak", 400, 30);
        aged(r"DISM\dism.log", 333, 0);
        aged(r"WindowsUpdate\WindowsUpdate.20261001.etl", 600, 30);
        aged(r"MeasuredBoot\0000000001-0000000000.log", 777, 30);
        let target = WindowsLogs { root: Some(temp.str()), administrator: Some(true), ..WindowsLogs::default() };
        (temp, target)
    }

    #[test]
    fn is_report_only_without_administrator_rights() {
        let (_temp, target) = setup();
        let target = WindowsLogs { administrator: Some(false), ..target };
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert_eq!(result.estimated_bytes, Some(6000));
        assert!(result.message.contains("Needs administrator rights"), "{}", result.message);
    }

    #[test]
    fn deletes_rotated_cbs_logs_and_old_dism_and_windows_update_logs_only() {
        let (temp, target) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(6000));
        for gone in [
            r"CBS\CbsPersist_20261110160005.log",
            r"CBS\CbsPersist_20261001000000.cab",
            r"DISM\dism.log.bak",
            r"WindowsUpdate\WindowsUpdate.20261001.etl",
        ] {
            assert!(!temp.path().join(gone).exists(), "{gone}");
        }
        for kept in [
            r"CBS\CbsPersist_20261117000000.log",
            r"CBS\CBS.log",
            r"CBS\FilterList.log",
            r"DISM\dism.log",
            r"MeasuredBoot\0000000001-0000000000.log",
        ] {
            assert!(temp.path().join(kept).exists(), "{kept}");
        }
    }

    #[test]
    fn checks_administrator_rights_again_during_cleanup() {
        let (temp, target) = setup();
        let target = WindowsLogs { administrator: Some(false), ..target };
        let outcome = target.clean(&CleanContext::default()).unwrap();
        assert_eq!(outcome.status, Status::Skipped);
        assert!(temp.path().join(r"CBS\CbsPersist_20261001000000.cab").exists());
    }
}
