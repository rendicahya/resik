//! npm cache target (npm), from DeveloperCleanup/Npm.ps1
//! (https://docs.npmjs.com/cli/commands/npm-cache).
//!
//! Uses npm's own commands, verified against npm 11:
//!   npm config get cache       read-only; prints the cache directory
//!   npm cache clean --force    removes <cache>\_cacache, npm's package cache
//! npm derives "<cache>\_cacache" from the cache setting, so the npx cache
//! (_npx) and logs (_logs) in the same folder are left alone. npm ships as
//! npm.cmd, so only fixed arguments are passed to it.

use std::path::{Path, PathBuf};

use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;

const NOT_FOUND: &str = "npm was not found on PATH.";

pub struct Npm {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Npm {
    fn default() -> Self {
        Npm {
            meta: TargetMeta::new(
                "npm",
                "npm cache",
                Category::Developer,
                Risk::Low,
                "Removes the npm package cache (_cacache) by running \"npm cache clean --force\". node_modules \
                 folders and projects are not touched; npm downloads packages again when it next needs them.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Npm {
    /// npm.cmd and the validated <cache>\_cacache folder.
    fn content(&self) -> Result<(PathBuf, String), String> {
        let npm = self.tools.resolve("npm", ".cmd").ok_or(NOT_FOUND)?;
        let cache_dir = super::tool_line(&self.tools, &npm, &["config", "get", "cache"], false)?;
        if let Some(issue) = filesystem::safety_issue(&cache_dir) {
            return Err(format!("Refusing to clean the npm cache: {issue}"));
        }
        Ok((npm, super::join(&cache_dir, "_cacache")))
    }
}

impl Target for Npm {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("npm", ".cmd") {
            Some(npm) => Detection { available: true, details: npm.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_npm, content) = self.content()?;
        Ok(super::measured_analysis(&content))
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (npm, content) = self.content()?;
        if !Path::new(&content).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {content}; nothing to clean.")));
        }
        Ok(super::tool_clean(&self.tools, &npm, &["cache", "clean", "--force"], &content, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::native::{NativeRun, RunStatus};
    use crate::test_support::TempDir;

    fn setup_reporting(reported: Option<String>) -> (TempDir, Npm, Calls) {
        let temp = TempDir::new();
        temp.file(r"npm\_cacache\content-v2\a", 3000);
        temp.file(r"npm\_npx\keep\package.json", 50);
        let cache = temp.path().join("npm").to_string_lossy().into_owned();
        let reported = reported.unwrap_or(cache.clone());
        let (tools, calls) = fake_tools(&[("npm", &[r"C:\fake\npm.cmd"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["config", "get", "cache"] => ok.with_stdout(&format!("{reported}\n")),
                ["cache", "clean", ..] => {
                    std::fs::remove_dir_all(Path::new(&cache).join("_cacache")).unwrap();
                    ok
                }
                _ => panic!("unexpected npm call {arguments:?}"),
            }
        });
        (temp, Npm { tools, ..Npm::default() }, calls)
    }

    #[test]
    fn is_not_detected_when_npm_cmd_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Npm { tools, ..Npm::default() }).status, Status::Skipped);
    }

    #[test]
    fn measures_only_cacache() {
        let (_temp, target, calls) = setup_reporting(None);
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(3000));
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn runs_npm_cache_clean_force_and_keeps_the_npx_cache() {
        let (temp, target, calls) = setup_reporting(None);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "clean")[0][1..], ["cache", "clean", "--force"]);
        assert_eq!(result.measured_bytes, Some(3000));
        assert!(temp.path().join(r"npm\_npx\keep\package.json").exists());
    }

    #[test]
    fn skips_when_there_is_no_cacache() {
        let (temp, target, calls) = setup_reporting(None);
        std::fs::remove_dir_all(temp.path().join(r"npm\_cacache")).unwrap();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn refuses_a_protected_cache_location() {
        let (_temp, target, calls) = setup_reporting(Some(crate::win::user_profile()));
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean the npm cache"), "{}", result.message);
        assert!(calls_with(&calls, "clean").is_empty());
    }
}
