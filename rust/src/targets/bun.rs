//! Bun package cache target (bun), from DeveloperCleanup/Bun.ps1
//! (https://bun.com/docs/pm/cli/pm).
//!
//!   bun pm cache        read-only; prints the path of Bun's global cache
//!   bun pm cache rm     removes everything in the global cache
//!
//! Both commands run in the user profile folder, so a bunfig.toml in the
//! folder Resik was started in cannot change which cache is reported. Projects
//! keep their node_modules; Bun downloads packages again when needed.
//! Verified against Bun's documentation only: Bun was not installed on the
//! development machine.

use std::path::{Path, PathBuf};

use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;

const NOT_FOUND: &str = "bun was not found on PATH.";

pub struct Bun {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Bun {
    fn default() -> Self {
        Bun {
            meta: TargetMeta::new(
                "bun",
                "Bun package cache",
                Category::Developer,
                Risk::Low,
                "Removes downloaded packages from Bun's global cache by running \"bun pm cache rm\". Projects and \
                 their node_modules folders are not touched; Bun downloads packages again when needed.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Bun {
    /// bun and the validated cache folder.
    fn cache(&self) -> Result<(PathBuf, String), String> {
        let bun = self.tools.resolve("bun", ".exe").ok_or(NOT_FOUND)?;
        let line = super::tool_line(&self.tools, &bun, &["pm", "cache"], true)?;
        let cache_dir = line.trim_end_matches(['\\', '/']).replace('/', "\\");
        if let Some(issue) = filesystem::safety_issue(&cache_dir) {
            return Err(format!("Refusing to clean the Bun cache: {issue}"));
        }
        Ok((bun, cache_dir))
    }
}

impl Target for Bun {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("bun", ".exe") {
            Some(bun) => Detection { available: true, details: bun.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_bun, cache_dir) = self.cache()?;
        Ok(super::measured_analysis(&cache_dir))
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the folder instead of trusting the analysis.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (bun, cache_dir) = self.cache()?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {cache_dir}; nothing to clean.")));
        }
        Ok(super::tool_clean(&self.tools, &bun, &["pm", "cache", "rm"], &cache_dir, true))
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
    use std::sync::{Arc, Mutex};

    fn setup() -> (TempDir, Arc<Mutex<String>>, Bun, Calls) {
        let temp = TempDir::new();
        temp.file(r"bun\left-pad@1.3.0@@@1\index.js", 1200);
        let output = Arc::new(Mutex::new(format!("{}\n", temp.path().join("bun").display())));
        let (printed, folder) = (output.clone(), temp.path().join("bun"));
        let (tools, calls) = fake_tools(&[("bun", &[r"C:\fake\bun.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["pm", "cache"] => ok.with_stdout(&printed.lock().unwrap()),
                ["pm", "cache", "rm"] => {
                    for entry in std::fs::read_dir(&folder).unwrap() {
                        std::fs::remove_dir_all(entry.unwrap().path()).unwrap();
                    }
                    ok
                }
                _ => panic!("unexpected bun call {arguments:?}"),
            }
        });
        (temp, output, Bun { tools, ..Bun::default() }, calls)
    }

    #[test]
    fn is_low_risk_and_chosen_by_all() {
        let target = Bun::default();
        assert_eq!(target.meta.risk, Risk::Low);
        assert!(!target.meta.explicit_only);
    }

    #[test]
    fn is_not_detected_when_bun_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Bun { tools, ..Bun::default() }).status, Status::Skipped);
    }

    #[test]
    fn measures_the_cache_without_cleaning_it() {
        let (_temp, _output, target, calls) = setup();
        assert_eq!(analyze_target(&target).estimated_bytes, Some(1200));
        assert!(calls_with(&calls, "rm").is_empty());
    }

    #[test]
    fn runs_bun_pm_cache_rm_in_the_user_profile_folder() {
        let (_temp, _output, target, calls) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "rm")[0][1..], ["pm", "cache", "rm"]);
        let profile = Some(crate::native::tool_working_directory());
        assert_eq!(working_directories(), [profile.clone(), profile]);
        assert_eq!(result.measured_bytes, Some(1200));
    }

    #[test]
    fn refuses_a_protected_location() {
        let (_temp, output, target, calls) = setup();
        *output.lock().unwrap() = crate::win::user_profile();
        let result = clean_target(&target, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean the Bun cache"), "{}", result.message);
        assert!(calls_with(&calls, "rm").is_empty());
    }

    #[test]
    fn rejects_unexpected_output() {
        let (_temp, output, target, calls) = setup();
        *output.lock().unwrap() = "one\ntwo\n".to_string();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Failed);
        assert!(calls_with(&calls, "rm").is_empty());
    }
}
