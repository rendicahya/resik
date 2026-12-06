//! Deno cache target (deno), from DeveloperCleanup/Deno.ps1
//! (https://docs.deno.com/runtime/reference/cli/clean/).
//!
//!   deno info --json    read-only; "denoDir" is the cache folder (DENO_DIR)
//!   deno clean          removes the whole DENO_DIR folder
//!
//! DENO_DIR holds downloaded remote modules, npm packages, and compiled
//! TypeScript, but also the localStorage data of Deno scripts, so the target
//! is Medium risk. Scripts installed with "deno install -g" live elsewhere and
//! are kept. Commands run in the user profile folder, so a deno.json in the
//! folder Resik was started in is not read.
//! Verified against Deno's documentation and source only: Deno was not
//! installed on the development machine.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::filesystem;
use crate::json;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};

const NOT_FOUND: &str = "deno was not found on PATH.";

pub struct Deno {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Deno {
    fn default() -> Self {
        Deno {
            meta: TargetMeta::new(
                "deno",
                "Deno cache",
                Category::Developer,
                Risk::Medium,
                "Removes Deno's cache folder (DENO_DIR) by running \"deno clean\": downloaded modules, npm packages, \
                 compiled TypeScript, and the localStorage data of Deno scripts. Projects and installed scripts are \
                 not touched, but scripts download their dependencies again and fail while offline.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Deno {
    /// deno and the validated DENO_DIR.
    fn deno_dir(&self) -> Result<(PathBuf, String), String> {
        let deno = self.tools.resolve("deno", ".exe").ok_or(NOT_FOUND)?;
        let profile = native::tool_working_directory();
        let run = self.tools.run_in(&deno, &["info", "--json"], Duration::from_secs(60), Some(&profile));
        if run.status != RunStatus::Success {
            return Err(native::failure_message(&run));
        }
        let unexpected = || format!("Unexpected output from '{}'.", run.command);
        let info = json::parse(run.stdout.trim()).map_err(|_| unexpected())?;
        let deno_dir = match info.get("denoDir").and_then(json::Value::as_str) {
            Some(text) if !text.trim().is_empty() => text.trim().trim_end_matches(['\\', '/']).replace('/', "\\"),
            _ => return Err(unexpected()),
        };
        if let Some(issue) = filesystem::safety_issue(&deno_dir) {
            return Err(format!("Refusing to clean DENO_DIR: {issue}"));
        }
        Ok((deno, deno_dir))
    }
}

impl Target for Deno {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("deno", ".exe") {
            Some(deno) => Detection { available: true, details: deno.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_deno, deno_dir) = self.deno_dir()?;
        Ok(super::measured_analysis(&deno_dir))
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the folder instead of trusting the analysis.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (deno, deno_dir) = self.deno_dir()?;
        if !Path::new(&deno_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {deno_dir}; nothing to clean.")));
        }
        Ok(super::tool_clean(&self.tools, &deno, &["clean"], &deno_dir, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::native::NativeRun;
    use crate::native::testing::{Calls, calls_with, fake_tools, working_directories};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    fn info(deno_dir: &str) -> String {
        let escaped = deno_dir.replace('\\', "\\\\");
        format!("{{\n  \"version\": 1,\n  \"denoDir\": \"{escaped}\",\n  \"modulesCache\": \"{escaped}\\\\remote\"\n}}")
    }

    fn setup() -> (TempDir, Arc<Mutex<String>>, Deno, Calls) {
        let temp = TempDir::new();
        temp.file(r"deno\remote\https\deno.land\abc", 900);
        temp.file(r"deno\npm\registry.npmjs.org\x.tgz", 600);
        let folder = temp.path().join("deno");
        let output = Arc::new(Mutex::new(info(&folder.to_string_lossy())));
        let printed = output.clone();
        let (tools, calls) = fake_tools(&[("deno", &[r"C:\fake\deno.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["info", "--json"] => ok.with_stdout(&printed.lock().unwrap()),
                ["clean"] => {
                    std::fs::remove_dir_all(&folder).unwrap();
                    ok
                }
                _ => panic!("unexpected deno call {arguments:?}"),
            }
        });
        (temp, output, Deno { tools, ..Deno::default() }, calls)
    }

    #[test]
    fn is_medium_risk() {
        assert_eq!(Deno::default().meta.risk, Risk::Medium);
    }

    #[test]
    fn is_not_detected_when_deno_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Deno { tools, ..Deno::default() }).status, Status::Skipped);
    }

    #[test]
    fn measures_deno_dir_without_cleaning_it() {
        let (_temp, _output, target, calls) = setup();
        assert_eq!(analyze_target(&target).estimated_bytes, Some(1500));
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn runs_deno_clean_in_the_user_profile_folder() {
        let (_temp, _output, target, calls) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "clean")[0][1..], ["clean"]);
        let profile = Some(native::tool_working_directory());
        assert_eq!(working_directories(), [profile.clone(), profile]);
        assert_eq!(result.measured_bytes, Some(1500));
    }

    #[test]
    fn skips_when_deno_dir_does_not_exist() {
        let (temp, _output, target, calls) = setup();
        std::fs::remove_dir_all(temp.path().join("deno")).unwrap();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn refuses_a_protected_location() {
        let (_temp, output, target, calls) = setup();
        *output.lock().unwrap() = info(&crate::win::user_profile());
        let result = clean_target(&target, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean DENO_DIR"), "{}", result.message);
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn rejects_output_without_deno_dir() {
        let (_temp, output, target, calls) = setup();
        *output.lock().unwrap() = r#"{"version":1}"#.to_string();
        let result = clean_target(&target, None, CleanContext::default());
        assert!(result.message.contains("Unexpected output from 'deno.exe info --json'"), "{}", result.message);
        assert!(calls_with(&calls, "clean").is_empty());
    }
}
