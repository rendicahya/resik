//! pnpm store target (pnpm), from DeveloperCleanup/Pnpm.ps1
//! (https://pnpm.io/cli/store).
//!
//! Uses pnpm's own commands:
//!   pnpm store path     read-only; prints the active store directory
//!   pnpm store prune    removes packages that no project references
//! Pruning keeps every package a project still uses, so the amount it frees
//! cannot be known in advance and pnpm has no preview: the analysis reports
//! the store's size but no estimate. Both commands run in the user profile
//! folder, so a project's .npmrc in the current folder cannot change which
//! store is read and pruned.
//! Verified against pnpm's documentation only: pnpm was not installed on the
//! development machine. pnpm is pnpm.exe (standalone, Scoop) or pnpm.cmd
//! (npm, Corepack); only fixed arguments are passed to it.

use std::path::{Path, PathBuf};

use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;
use crate::report::format_size_u64;

const NOT_FOUND: &str = "pnpm was not found on PATH.";

pub struct Pnpm {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Pnpm {
    fn default() -> Self {
        Pnpm {
            meta: TargetMeta::new(
                "pnpm",
                "pnpm store",
                Category::Developer,
                Risk::Low,
                "Removes packages that no project uses from the pnpm store by running \"pnpm store prune\". Packages \
                 your projects use are kept; pnpm downloads removed ones again if a project needs them.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Pnpm {
    fn executable(&self) -> Option<PathBuf> {
        self.tools.resolve("pnpm", ".exe").or_else(|| self.tools.resolve("pnpm", ".cmd"))
    }

    /// pnpm and the validated store folder.
    fn store(&self) -> Result<(PathBuf, String), String> {
        let pnpm = self.executable().ok_or(NOT_FOUND)?;
        let store = super::tool_line(&self.tools, &pnpm, &["store", "path"], true)?;
        if let Some(issue) = filesystem::safety_issue(&store) {
            return Err(format!("Refusing to prune the pnpm store: {issue}"));
        }
        Ok((pnpm, store))
    }
}

impl Target for Pnpm {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.executable() {
            Some(pnpm) => Detection { available: true, details: pnpm.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_pnpm, store) = self.store()?;
        let size = filesystem::measure_path_set(&[PathBuf::from(&store)]);
        let mut details = format!(
            "{store} ({} in {} files); pruning removes only packages no project uses, which cannot be previewed",
            format_size_u64(Some(size.bytes)),
            size.files
        );
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: None, details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (pnpm, store) = self.store()?;
        if !Path::new(&store).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No store at {store}; nothing to prune.")));
        }
        Ok(super::tool_clean(&self.tools, &pnpm, &["store", "prune"], &store, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::native::testing::{Calls, calls_with, fake_tools, working_directories};
    use crate::native::{NativeRun, RunStatus};
    use crate::test_support::TempDir;

    fn setup_reporting(reported: Option<String>) -> (TempDir, Pnpm, Calls) {
        let temp = TempDir::new();
        temp.file(r"store\files\00\a", 2000);
        temp.file(r"store\files\01\b", 500);
        let store = temp.path().join("store").to_string_lossy().into_owned();
        let reported = reported.unwrap_or(store.clone());
        let (mut tools, calls) = fake_tools(&[], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["store", "path"] => ok.with_stdout(&format!("{reported}\r\n")),
                ["store", "prune"] => {
                    std::fs::remove_dir_all(Path::new(&store).join(r"files\01")).unwrap();
                    ok
                }
                _ => panic!("unexpected pnpm call {arguments:?}"),
            }
        });
        tools.resolve = Some(Box::new(|name, extension| {
            if name == "pnpm" && extension == ".exe" { vec![PathBuf::from(r"C:\fake\pnpm.exe")] } else { Vec::new() }
        }));
        (temp, Pnpm { tools, ..Pnpm::default() }, calls)
    }

    #[test]
    fn is_not_detected_when_pnpm_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Pnpm { tools, ..Pnpm::default() }).status, Status::Skipped);
    }

    #[test]
    fn also_finds_a_pnpm_cmd_shim() {
        let (mut tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        tools.resolve = Some(Box::new(|name, extension| {
            if name == "pnpm" && extension == ".cmd" { vec![PathBuf::from(r"C:\fake\pnpm.cmd")] } else { Vec::new() }
        }));
        assert_eq!(Pnpm { tools, ..Pnpm::default() }.detect().unwrap().details, r"C:\fake\pnpm.cmd");
    }

    #[test]
    fn reports_the_store_size_but_no_estimate_because_prune_cannot_be_previewed() {
        let (temp, target, calls) = setup_reporting(None);
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, None);
        let store = temp.path().join("store").to_string_lossy().into_owned();
        assert!(result.message.starts_with(&format!("{store} (2.4 KB in 2 files)")), "{}", result.message);
        assert!(result.message.ends_with("cannot be previewed"));
        assert!(calls_with(&calls, "prune").is_empty());
        assert_eq!(working_directories(), [Some(native_profile())]);
    }

    fn native_profile() -> PathBuf {
        crate::native::tool_working_directory()
    }

    #[test]
    fn runs_pnpm_store_prune_in_the_user_profile_folder_and_measures_what_it_removed() {
        let (_temp, target, calls) = setup_reporting(None);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "prune")[0][1..], ["store", "prune"]);
        assert_eq!(working_directories(), [Some(native_profile()), Some(native_profile())]);
        assert_eq!(result.measured_bytes, Some(500));
    }

    #[test]
    fn refuses_a_protected_store_location() {
        let (_temp, target, calls) = setup_reporting(Some(crate::win::user_profile()));
        let result = clean_target(&target, None, CleanContext::default());
        assert!(result.message.contains("Refusing to prune the pnpm store"), "{}", result.message);
        assert!(calls_with(&calls, "prune").is_empty());
    }

    #[test]
    fn skips_a_store_that_does_not_exist() {
        let (temp, target, calls) = setup_reporting(None);
        std::fs::remove_dir_all(temp.path().join("store")).unwrap();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&calls, "prune").is_empty());
    }
}
