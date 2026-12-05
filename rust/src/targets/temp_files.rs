//! Temporary files target (temp-files), from WindowsCleanup/TempFiles.ps1.
//!
//! Windows has no command for this, so Resik deletes files itself, the way Disk
//! Cleanup's "Temporary files" item does: only files older than 7 days (both
//! last written and created more than 7 days ago), in
//!   your temp folder (TEMP, normally %LOCALAPPDATA%\Temp), and
//!   %WINDIR%\Temp, only when Resik runs as administrator.
//! Files in use are skipped and reported. Empty subfolders created more than 7
//! days ago are removed afterwards. Links are neither followed nor deleted.
//! The temp folder must be named Temp or Tmp, so a TEMP variable pointing at an
//! ordinary folder (such as Documents) is refused.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::cleanup::{self, AgedFileLocation};
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::util::{eq_ignore_case, full_path};
use crate::win;

const AGE_DAYS: u64 = 7;

/// The fields other than `meta` are `None` outside tests, which point them
/// at temporary folders.
pub struct TempFiles {
    meta: TargetMeta,
    user_temp: Option<String>,
    windows_temp: Option<String>,
    administrator: Option<bool>,
    protected: Option<Vec<String>>,
}

impl Default for TempFiles {
    fn default() -> Self {
        TempFiles {
            meta: TargetMeta::new(
                "temp-files",
                "Temporary files",
                Category::Windows,
                Risk::Low,
                "Deletes files older than 7 days in your temp folder (%TEMP%), and in %WINDIR%\\Temp when Resik runs \
                 as administrator, like Disk Cleanup's \"Temporary files\". Newer files and files in use are kept, so \
                 running apps and installers are not disturbed.",
            ),
            user_temp: None,
            windows_temp: None,
            administrator: None,
            protected: None,
        }
    }
}

impl TempFiles {
    fn user_temp(&self) -> String {
        self.user_temp
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().trim_end_matches('\\').to_string())
    }

    fn windows_temp(&self) -> String {
        self.windows_temp
            .clone()
            .unwrap_or_else(|| super::join(&win::known_folder(&win::FOLDERID_WINDOWS).unwrap_or_default(), "Temp"))
    }

    fn is_administrator(&self) -> bool {
        self.administrator.unwrap_or_else(win::is_administrator)
    }

    fn protected_paths(&self) -> Vec<String> {
        self.protected.clone().unwrap_or_else(filesystem::protected_paths)
    }

    /// TEMP and TMP are protected so that no other target empties them; this
    /// target may search them, because it deletes only old files and empty
    /// subfolders. Every other protected location still applies.
    fn checked(path: &str, protected: &[String]) -> Result<String, String> {
        let full = full_path(path).unwrap_or_default();
        let others: Vec<String> = protected.iter().filter(|p| !eq_ignore_case(p, &full)).cloned().collect();
        if let Some(issue) = filesystem::path_safety_issue(path, &others) {
            return Err(format!("Refusing to clean temporary files: {issue}"));
        }
        let leaf = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !eq_ignore_case(&leaf, "Temp") && !eq_ignore_case(&leaf, "Tmp") {
            return Err(format!("Refusing to clean temporary files: {path} is not a folder named Temp or Tmp."));
        }
        Ok(path.to_string())
    }

    /// The locations to clean; %WINDIR%\Temp only as administrator.
    fn locations(&self, protected: &[String]) -> Result<Vec<AgedFileLocation>, String> {
        let before = SystemTime::now() - Duration::from_secs(AGE_DAYS * 86_400);
        let mut paths = vec![Self::checked(&self.user_temp(), protected)?];
        if self.is_administrator() {
            let windows_temp = Self::checked(&self.windows_temp(), protected)?;
            if !paths.iter().any(|p| eq_ignore_case(p, &windows_temp)) {
                paths.push(windows_temp);
            }
        }
        Ok(paths
            .into_iter()
            .filter(|path| Path::new(path).is_dir())
            .map(|path| AgedFileLocation {
                path,
                before,
                include: vec!["*".to_string()],
                recurse: true,
                prune_folders: true,
                allow_protected_root: true,
            })
            .collect())
    }
}

impl Target for TempFiles {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let path = self.user_temp();
        if !Path::new(&path).is_dir() {
            return Ok(Detection::missing(&format!("No temp folder at {path}.")));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let locations = self.locations(&self.protected_paths())?;
        if locations.is_empty() {
            return Ok(Analysis { estimated_bytes: Some(0), details: "No temp folder found.".to_string() });
        }
        let size = cleanup::measure_aged_locations(&locations);
        let paths: Vec<&str> = locations.iter().map(|l| l.path.as_str()).collect();
        let mut details = format!("{} file(s) older than {AGE_DAYS} days in {}", size.files, paths.join(" and "));
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        if !self.is_administrator() {
            details.push_str(&format!("; {} needs administrator rights and is not included", self.windows_temp()));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        // Finds the files again instead of trusting the analysis.
        let protected = self.protected_paths();
        let locations = self.locations(&protected)?;
        if locations.is_empty() {
            return Ok(CleanOutcome::skipped("No temp folder found; nothing to clean."));
        }
        cleanup::measured_aged_deletion_with(
            &locations,
            "the temp folders",
            "Files that running apps keep open were skipped.",
            &protected,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::{TempDir, junction, set_age};
    use std::path::PathBuf;

    struct Setup {
        base: TempDir,
        temp: PathBuf,
        windows_temp: PathBuf,
    }

    impl Setup {
        fn new() -> Self {
            let base = TempDir::new();
            let aged = |relative: &str, size: usize, days: i64| set_age(&base.file(relative, size), days);
            aged(r"Temp\old.tmp", 1000, 30);
            aged(r"Temp\setup\old.cab", 500, 30);
            aged(r"Temp\new.tmp", 40, 1);
            aged(r"Temp\mixed\new.dat", 30, 0);
            aged(r"Temp\mixed\old.dat", 20, 30);
            aged(r"Windows\Temp\old.log", 600, 30);
            set_age(&base.path().join(r"Temp\setup"), 30);
            set_age(&base.path().join(r"Temp\mixed"), 30);
            let temp = base.path().join("Temp");
            let windows_temp = base.path().join(r"Windows\Temp");
            Setup { base, temp, windows_temp }
        }

        fn target(&self) -> TempFiles {
            TempFiles {
                user_temp: Some(self.temp.to_string_lossy().into_owned()),
                windows_temp: Some(self.windows_temp.to_string_lossy().into_owned()),
                administrator: Some(false),
                ..TempFiles::default()
            }
        }
    }

    fn clean(target: &TempFiles) -> crate::model::TargetResult {
        clean_target(target, None, CleanContext::default())
    }

    #[test]
    fn is_low_risk_and_chosen_by_all() {
        let target = TempFiles::default();
        assert_eq!(target.meta().risk, Risk::Low);
        assert!(!target.meta().explicit_only);
    }

    #[test]
    fn measures_only_files_older_than_7_days_in_the_user_temp_folder() {
        let setup = Setup::new();
        let result = analyze_target(&setup.target());
        assert_eq!(result.estimated_bytes, Some(1520));
        assert_eq!(
            result.message,
            format!(
                "3 file(s) older than 7 days in {}; {} needs administrator rights and is not included",
                setup.temp.display(),
                setup.windows_temp.display()
            )
        );
        assert!(setup.temp.join("old.tmp").exists());
    }

    #[test]
    fn deletes_old_files_and_old_empty_folders_and_keeps_new_files() {
        let setup = Setup::new();
        let result = clean(&setup.target());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1520));
        assert_eq!(result.message, "Deleted 3 file(s) in the temp folders and 1 empty folder(s)");
        assert!(!setup.temp.join("old.tmp").exists());
        assert!(!setup.temp.join("setup").exists());
        assert!(setup.temp.join("new.tmp").exists());
        assert!(setup.temp.join(r"mixed\new.dat").exists());
        assert!(setup.windows_temp.join("old.log").exists());
    }

    #[test]
    fn includes_windows_temp_as_administrator() {
        let setup = Setup::new();
        let target = TempFiles { administrator: Some(true), ..setup.target() };
        assert_eq!(clean(&target).measured_bytes, Some(2120));
        assert!(!setup.windows_temp.join("old.log").exists());
    }

    #[test]
    fn does_not_follow_a_junction_in_the_temp_folder() {
        let setup = Setup::new();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file("precious", 9000);
        set_age(&precious, 30);
        junction(&setup.temp.join("link"), elsewhere.path());
        assert_eq!(clean(&setup.target()).measured_bytes, Some(1520));
        assert!(precious.exists());
        assert!(setup.temp.join("link").exists());
    }

    #[test]
    fn reports_a_file_in_use_and_still_deletes_the_others() {
        use std::os::windows::fs::OpenOptionsExt;
        let setup = Setup::new();
        let handle = std::fs::OpenOptions::new().read(true).share_mode(0).open(setup.temp.join("old.tmp")).unwrap();
        let result = clean(&setup.target());
        drop(handle);
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(result.measured_bytes, Some(520));
        assert!(result.message.contains("1 file(s) could not be deleted"), "{}", result.message);
    }

    #[test]
    fn works_although_temp_is_a_protected_location() {
        let setup = Setup::new();
        let protected = vec![
            setup.temp.to_string_lossy().into_owned(),
            setup.base.path().join("Windows").to_string_lossy().into_owned(),
        ];
        let target = TempFiles { protected: Some(protected), ..setup.target() };
        let result = clean(&target);
        assert_eq!(result.status, Status::Success, "{}", result.message);
    }

    #[test]
    fn refuses_a_temp_folder_not_named_temp_or_tmp() {
        let setup = Setup::new();
        let thesis = setup.base.file(r"Documents\thesis.docx", 10);
        set_age(&thesis, 30);
        let target =
            TempFiles { user_temp: Some(setup.base.path().join("Documents").display().to_string()), ..setup.target() };
        let result = clean(&target);
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("is not a folder named Temp or Tmp"), "{}", result.message);
        assert!(thesis.exists());
    }

    #[test]
    fn still_refuses_another_protected_location() {
        let setup = Setup::new();
        let inner = setup.base.dir(r"Temp\inner");
        let target = TempFiles { protected: Some(vec![inner.to_string_lossy().into_owned()]), ..setup.target() };
        let result = clean(&target);
        assert!(result.message.contains("contains the protected location"), "{}", result.message);
        assert!(setup.temp.join("old.tmp").exists());
    }
}
