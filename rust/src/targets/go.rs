//! Go build cache and module cache targets (go-build, go-modules), from
//! DeveloperCleanup/Go.ps1
//! (https://pkg.go.dev/cmd/go#hdr-Remove_object_files_and_cached_files).
//!
//! Uses Go's own commands:
//!   go env GOCACHE         read-only; prints the build cache directory
//!   go clean -cache        removes the entire build cache
//!   go env GOMODCACHE      read-only; prints the module cache directory
//!   go clean -modcache     removes the entire module download cache
//! They are separate targets: the build cache only holds compiler output,
//! while the module cache holds downloaded source that offline builds and
//! replace directives may depend on. GOCACHE=off disables the build cache.
//! All commands run in the user profile folder, so a go.mod or go.work in the
//! current folder cannot make Go download a different toolchain first.
//! Verified against Go's documentation only: Go was not installed on the
//! development machine.

use std::path::{Path, PathBuf};

use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;

const NOT_FOUND: &str = "go was not found on PATH.";

pub struct GoCache {
    meta: TargetMeta,
    /// GOCACHE or GOMODCACHE.
    variable: &'static str,
    pub(super) tools: Tools,
}

pub fn go_build() -> GoCache {
    GoCache {
        meta: TargetMeta::new(
            "go-build",
            "Go build cache",
            Category::Developer,
            Risk::Low,
            "Removes the Go build cache (GOCACHE) by running \"go clean -cache\". Projects and downloaded modules \
             are not touched; the next builds and tests are slower while Go rebuilds it.",
        ),
        variable: "GOCACHE",
        tools: Tools::default(),
    }
}

pub fn go_modules() -> GoCache {
    GoCache {
        meta: TargetMeta::new(
            "go-modules",
            "Go module cache",
            Category::Developer,
            Risk::Medium,
            "Removes every downloaded Go module (GOMODCACHE) by running \"go clean -modcache\". Projects are not \
             touched, but builds download their modules again and fail while offline.",
        ),
        variable: "GOMODCACHE",
        tools: Tools::default(),
    }
}

impl GoCache {
    /// go and the validated folder, or `None` when the build cache is off.
    fn cache(&self) -> Result<(PathBuf, Option<String>), String> {
        let go = self.tools.resolve("go", ".exe").ok_or(NOT_FOUND)?;
        let value = super::tool_line(&self.tools, &go, &["env", self.variable], true)?;
        if self.variable == "GOCACHE" && value == "off" {
            return Ok((go, None));
        }
        if let Some(issue) = filesystem::safety_issue(&value) {
            return Err(format!("Refusing to clean {}: {issue}", self.variable));
        }
        Ok((go, Some(value)))
    }
}

impl Target for GoCache {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("go", ".exe") {
            Some(go) => Detection { available: true, details: go.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        match self.cache()? {
            (_, Some(cache_dir)) => Ok(super::measured_analysis(&cache_dir)),
            (_, None) => Ok(Analysis {
                estimated_bytes: Some(0),
                details: "The Go build cache is turned off (GOCACHE=off).".to_string(),
            }),
        }
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the folder instead of trusting the earlier
    /// analysis.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (go, cache_dir) = self.cache()?;
        let Some(cache_dir) = cache_dir.filter(|c| Path::new(c).is_dir()) else {
            return Ok(CleanOutcome::skipped(&format!("No {} folder; nothing to clean.", self.variable)));
        };
        let flag = if self.variable == "GOCACHE" { "-cache" } else { "-modcache" };
        Ok(super::tool_clean(&self.tools, &go, &["clean", flag], &cache_dir, true))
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
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type GoEnv = Arc<Mutex<HashMap<String, String>>>;

    fn setup() -> (TempDir, GoEnv, Tools, Calls) {
        let temp = TempDir::new();
        temp.file(r"go-build\00\a-d", 700);
        temp.file(r"pkg\mod\cache\download\x.zip", 3000);
        let env: GoEnv = Arc::new(Mutex::new(HashMap::from([
            ("GOCACHE".to_string(), temp.path().join("go-build").to_string_lossy().into_owned()),
            ("GOMODCACHE".to_string(), temp.path().join(r"pkg\mod").to_string_lossy().into_owned()),
        ])));
        let read = env.clone();
        let (tools, calls) = fake_tools(&[("go", &[r"C:\fake\go.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["env", variable] => ok.with_stdout(&format!("{}\n", read.lock().unwrap()[*variable])),
                ["clean", flag] => {
                    let variable = if *flag == "-cache" { "GOCACHE" } else { "GOMODCACHE" };
                    std::fs::remove_dir_all(&read.lock().unwrap()[variable]).unwrap();
                    ok
                }
                _ => panic!("unexpected go call {arguments:?}"),
            }
        });
        (temp, env, tools, calls)
    }

    #[test]
    fn is_not_detected_when_go_is_missing() {
        for make in [go_build, go_modules] {
            let (tools, _calls) =
                fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
            assert_eq!(analyze_target(&GoCache { tools, ..make() }).status, Status::Skipped);
        }
    }

    #[test]
    fn measures_each_cache_separately() {
        let (_temp, _env, tools, calls) = setup();
        assert_eq!(analyze_target(&GoCache { tools, ..go_build() }).estimated_bytes, Some(700));
        let (_temp, _env, tools, _calls) = setup();
        assert_eq!(analyze_target(&GoCache { tools, ..go_modules() }).estimated_bytes, Some(3000));
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn runs_go_clean_for_each_target_only() {
        for (make, flag, bytes, other) in
            [(go_build as fn() -> GoCache, "-cache", 700, "GOMODCACHE"), (go_modules, "-modcache", 3000, "GOCACHE")]
        {
            let (_temp, env, tools, calls) = setup();
            let before = working_directories().len();
            let result = clean_target(&GoCache { tools, ..make() }, None, CleanContext::default());
            assert_eq!(result.status, Status::Success, "{}", result.message);
            assert_eq!(calls_with(&calls, "clean")[0][1..], ["clean", flag]);
            let profile = Some(crate::native::tool_working_directory());
            assert_eq!(working_directories()[before..], [profile.clone(), profile]);
            assert_eq!(result.measured_bytes, Some(bytes));
            assert!(Path::new(&env.lock().unwrap()[other]).exists());
        }
    }

    #[test]
    fn skips_the_build_cache_when_gocache_is_off() {
        let (_temp, env, tools, calls) = setup();
        env.lock().unwrap().insert("GOCACHE".to_string(), "off".to_string());
        let target = GoCache { tools, ..go_build() };
        assert_eq!(analyze_target(&target).message, "The Go build cache is turned off (GOCACHE=off).");
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn refuses_a_protected_location() {
        let (_temp, env, tools, calls) = setup();
        env.lock().unwrap().insert("GOMODCACHE".to_string(), crate::win::user_profile());
        let result = clean_target(&GoCache { tools, ..go_modules() }, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean GOMODCACHE"), "{}", result.message);
        assert!(calls_with(&calls, "clean").is_empty());
    }
}
