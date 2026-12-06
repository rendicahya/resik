//! Yarn Classic cache target (yarn), from DeveloperCleanup/Yarn.ps1
//! (https://classic.yarnpkg.com/en/docs/cli/cache).
//!
//! Uses Yarn's own commands:
//!   yarn --version      read-only; only Yarn 1 (Classic) is supported
//!   yarn cache dir      read-only; prints the global cache directory
//!   yarn cache clean    clears the global cache
//! Yarn 2 and later keep a cache per project and clean a different one
//! depending on the folder they run in, so they are reported as not
//! supported. All commands run in the user profile folder, so a project's
//! .yarnrc, .npmrc, or Corepack "packageManager" field in the current folder
//! cannot change which Yarn runs or which cache is read and cleared.
//! Verified against Yarn Classic's documentation only: Yarn was not installed
//! on the development machine. Yarn ships as yarn.cmd (npm, Corepack, the
//! installer, Scoop), so only fixed arguments are passed to it.

use std::path::{Path, PathBuf};

use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;

const NOT_FOUND: &str = "yarn was not found on PATH.";

pub struct Yarn {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Yarn {
    fn default() -> Self {
        Yarn {
            meta: TargetMeta::new(
                "yarn",
                "Yarn cache",
                Category::Developer,
                Risk::Low,
                "Clears the global Yarn Classic (1.x) cache by running \"yarn cache clean\". node_modules folders and \
                 projects are not touched; Yarn downloads packages again when it next needs them.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Yarn {
    /// yarn.cmd and the validated cache folder, read again on every call.
    fn cache(&self) -> Result<(PathBuf, String), String> {
        let yarn = self.tools.resolve("yarn", ".cmd").ok_or(NOT_FOUND)?;
        let cache_dir = super::tool_line(&self.tools, &yarn, &["cache", "dir"], true)?;
        if let Some(issue) = filesystem::safety_issue(&cache_dir) {
            return Err(format!("Refusing to clean the Yarn cache: {issue}"));
        }
        Ok((yarn, cache_dir))
    }
}

impl Target for Yarn {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let Some(yarn) = self.tools.resolve("yarn", ".cmd") else {
            return Ok(Detection::missing(NOT_FOUND));
        };
        let version = super::tool_line(&self.tools, &yarn, &["--version"], true)?;
        if !version.starts_with("1.") {
            return Ok(Detection::missing(&format!(
                "Yarn {version} keeps its cache per project; only Yarn 1 (Classic) is supported."
            )));
        }
        Ok(Detection { available: true, details: format!("{} (Yarn {version})", yarn.display()) })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_yarn, cache_dir) = self.cache()?;
        Ok(super::measured_analysis(&cache_dir))
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the cache folder instead of trusting the
    /// earlier analysis.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (yarn, cache_dir) = self.cache()?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {cache_dir}; nothing to clean.")));
        }
        Ok(super::tool_clean(&self.tools, &yarn, &["cache", "clean"], &cache_dir, true))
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

    struct Setup {
        _temp: TempDir,
        cache: Arc<Mutex<String>>,
        version: Arc<Mutex<String>>,
        clean_fails: Arc<Mutex<bool>>,
        target: Yarn,
        calls: Calls,
    }

    fn setup() -> Setup {
        let temp = TempDir::new();
        temp.file(r"yarn\v6\npm-left-pad-1.3.0\package.json", 1500);
        let cache = Arc::new(Mutex::new(temp.path().join("yarn").to_string_lossy().into_owned()));
        let version = Arc::new(Mutex::new("1.22.22".to_string()));
        let clean_fails = Arc::new(Mutex::new(false));
        let (reported, shown, fails) = (cache.clone(), version.clone(), clean_fails.clone());
        let (tools, calls) = fake_tools(&[("yarn", &[r"C:\fake\yarn.cmd"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["--version"] => ok.with_stdout(&format!("{}\n", shown.lock().unwrap())),
                ["cache", "dir"] => ok.with_stdout(&format!("{}\n", reported.lock().unwrap())),
                ["cache", "clean"] if *fails.lock().unwrap() => {
                    NativeRun::failed(file, arguments, RunStatus::NonZeroExit, "yarn.cmd exited with code 1.", "")
                }
                ["cache", "clean"] => {
                    let folder = reported.lock().unwrap().clone();
                    for entry in std::fs::read_dir(&folder).unwrap() {
                        std::fs::remove_dir_all(entry.unwrap().path()).unwrap();
                    }
                    ok
                }
                _ => panic!("unexpected yarn call {arguments:?}"),
            }
        });
        Setup { _temp: temp, cache, version, clean_fails, target: Yarn { tools, ..Yarn::default() }, calls }
    }

    #[test]
    fn is_not_detected_when_yarn_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Yarn { tools, ..Yarn::default() }).status, Status::Skipped);
    }

    #[test]
    fn does_not_support_yarn_2_or_later() {
        let s = setup();
        *s.version.lock().unwrap() = "4.5.0".to_string();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::Skipped);
        assert_eq!(
            result.message,
            "Not detected: Yarn 4.5.0 keeps its cache per project; only Yarn 1 (Classic) is supported."
        );
    }

    #[test]
    fn measures_the_cache_that_yarn_cache_dir_reports() {
        let s = setup();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(1500));
        assert!(calls_with(&s.calls, "clean").is_empty());
    }

    #[test]
    fn runs_yarn_cache_clean_in_the_user_profile_folder() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&s.calls, "clean")[0][1..], ["cache", "clean"]);
        let profile = Some(crate::native::tool_working_directory());
        assert_eq!(working_directories(), [profile.clone(), profile]);
        assert_eq!(result.measured_bytes, Some(1500));
    }

    #[test]
    fn refuses_a_protected_cache_location() {
        let s = setup();
        *s.cache.lock().unwrap() = filesystem::local_app_data();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean the Yarn cache"), "{}", result.message);
        assert!(calls_with(&s.calls, "clean").is_empty());
    }

    #[test]
    fn reports_a_failed_clean() {
        let s = setup();
        *s.clean_fails.lock().unwrap() = true;
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::Failed);
    }
}
