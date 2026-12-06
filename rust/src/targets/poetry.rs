//! Poetry cache target (poetry), from DeveloperCleanup/Poetry.ps1
//! (https://python-poetry.org/docs/cli/#cache).
//!
//! Uses Poetry's own commands:
//!   poetry config cache-dir                          read-only; prints the cache directory
//!   poetry cache list                                read-only; prints one cache name per line
//!   poetry cache clear <name> --all --no-interaction removes that repository cache
//! "poetry cache clear" works on <cache-dir>\cache\repositories\<name>; the
//! artifacts folder (<cache-dir>\artifacts) is not touched by it, so Resik
//! neither measures nor removes it. Each cache is cleared by name, because
//! "poetry cache clear --all" without a name needs Poetry 2.3 or later.
//! --no-interaction answers Poetry's "Delete N entries?" question with its
//! default, yes; without it Poetry would wait for input.
//! Verified against Poetry's documentation and its source (console/commands/
//! cache/clear.py and list.py, config/config.py) only: Poetry was not
//! installed on the development machine.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::{self, MeasuredCommand};
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};

const NOT_FOUND: &str = "poetry was not found on PATH.";
const MINUTE: Duration = Duration::from_secs(60);

/// Poetry splits the cache argument at ':' and an option starts with '-', so
/// only plain names (`^[A-Za-z0-9][A-Za-z0-9._-]*$`) are passed back to it.
pub fn is_plain_cache_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub struct Poetry {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Poetry {
    fn default() -> Self {
        Poetry {
            meta: TargetMeta::new(
                "poetry",
                "Poetry cache",
                Category::Developer,
                Risk::Low,
                "Removes Poetry's repository caches (package metadata and downloads) by running \"poetry cache clear \
                 <name> --all\" for each cache that \"poetry cache list\" shows. Projects, lock files, and virtual \
                 environments are not touched; Poetry downloads packages again when it next needs them.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Poetry {
    /// poetry, the validated <cache-dir>\cache\repositories folder, and the
    /// cache names, read again on every call.
    fn caches(&self) -> Result<(PathBuf, String, Vec<String>), String> {
        let poetry = self.tools.resolve("poetry", ".exe").ok_or(NOT_FOUND)?;
        let line = native::single_line(&self.tools.run(&poetry, &["config", "cache-dir"], MINUTE))?;
        let cache_dir = filesystem::expand_configured_path(&line).trim_end_matches('\\').to_string();
        if let Some(issue) = filesystem::safety_issue(&cache_dir) {
            return Err(format!("Refusing to clean the Poetry cache: {issue}"));
        }
        let full = crate::util::full_path(&cache_dir).unwrap_or(cache_dir);
        let repositories = super::join(&full, r"cache\repositories");
        if let Some(issue) = filesystem::safety_issue(&repositories) {
            return Err(format!("Refusing to clean the Poetry cache: {issue}"));
        }
        let run = self.tools.run(&poetry, &["cache", "list"], MINUTE);
        if run.status != RunStatus::Success {
            return Err(native::failure_message(&run));
        }
        // "No caches found" goes to stderr, so stdout holds only names.
        let names = run.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
        Ok((poetry, repositories, names))
    }
}

impl Target for Poetry {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("poetry", ".exe") {
            Some(poetry) => Detection { available: true, details: poetry.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_poetry, repositories, names) = self.caches()?;
        if names.is_empty() {
            return Ok(Analysis { estimated_bytes: Some(0), details: format!("No caches in {repositories}") });
        }
        let size = filesystem::measure_path_set(&[PathBuf::from(&repositories)]);
        let mut details = format!("{repositories} ({}; {} files)", names.join(", "), size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the cache location instead of trusting the
    /// earlier analysis, then clears each cache with its own command so a
    /// failure in one is reported without hiding the others.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (poetry, repositories, names) = self.caches()?;
        if names.is_empty() {
            return Ok(CleanOutcome::skipped(&format!("No caches in {repositories}; nothing to clean.")));
        }
        let mut outcomes = Vec::new();
        for name in &names {
            if !is_plain_cache_name(name) {
                outcomes.push(CleanOutcome {
                    status: Status::Failed,
                    details: format!("Skipped the cache '{name}': its name is not a plain name."),
                    measured_bytes: None,
                    free_space_change_bytes: None,
                });
                continue;
            }
            let arguments = ["cache", "clear", name.as_str(), "--all", "--no-interaction"];
            let mut command = MeasuredCommand::new(&poetry, &arguments);
            command.measure_paths = vec![Path::new(&repositories).join(name)];
            command.free_space_path = Some(repositories.clone());
            command.timeout = Duration::from_secs(1800);
            command.runner = self.tools.runner();
            outcomes.push(command.run());
        }
        Ok(cleanup::join_outcomes(&outcomes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::native::NativeRun;
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    struct Setup {
        temp: TempDir,
        cache_dir: String,
        names: Arc<Mutex<String>>,
        failing: Arc<Mutex<String>>,
        target: Poetry,
        calls: Calls,
    }

    fn setup_reporting(reported: Option<String>) -> Setup {
        let temp = TempDir::new();
        temp.file(r"poetry\cache\repositories\PyPI\_http\a", 3000);
        temp.file(r"poetry\cache\repositories\private\_http\b", 1000);
        temp.file(r"poetry\artifacts\keep.whl", 500);
        let cache_dir = temp.path().join("poetry").to_string_lossy().into_owned();
        let names = Arc::new(Mutex::new("PyPI\nprivate\n".to_string()));
        let failing = Arc::new(Mutex::new(String::new()));
        let (reported, repositories) =
            (reported.unwrap_or(cache_dir.clone()), format!(r"{cache_dir}\cache\repositories"));
        let (listed, fails) = (names.clone(), failing.clone());
        let (tools, calls) = fake_tools(&[("poetry", &[r"C:\fake\poetry.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["config", "cache-dir"] => ok.with_stdout(&format!("{reported}\n")),
                ["cache", "list"] => ok.with_stdout(&listed.lock().unwrap()),
                ["cache", "clear", name, ..] if *name == fails.lock().unwrap().as_str() => {
                    NativeRun::failed(file, arguments, RunStatus::NonZeroExit, "poetry exited with code 1.", "")
                }
                ["cache", "clear", name, ..] => {
                    std::fs::remove_dir_all(Path::new(&repositories).join(name)).unwrap();
                    ok
                }
                _ => panic!("unexpected poetry call {arguments:?}"),
            }
        });
        Setup { temp, cache_dir, names, failing, target: Poetry { tools, ..Poetry::default() }, calls }
    }

    fn setup() -> Setup {
        setup_reporting(None)
    }

    fn cleared(calls: &Calls) -> Vec<String> {
        calls_with(calls, "clear").iter().map(|c| c[1..].join(" ")).collect()
    }

    #[test]
    fn is_not_detected_when_poetry_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Poetry { tools, ..Poetry::default() }).status, Status::Skipped);
    }

    #[test]
    fn measures_only_the_repository_caches_and_cleans_nothing() {
        let s = setup();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(4000));
        assert!(cleared(&s.calls).is_empty());
    }

    #[test]
    fn clears_each_cache_by_name_and_keeps_the_artifacts() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(
            cleared(&s.calls),
            ["cache clear PyPI --all --no-interaction", "cache clear private --all --no-interaction"]
        );
        assert_eq!(result.measured_bytes, Some(4000));
        assert!(Path::new(&s.cache_dir).join(r"artifacts\keep.whl").exists());
        drop(s.temp);
    }

    #[test]
    fn skips_when_there_are_no_caches() {
        let s = setup();
        *s.names.lock().unwrap() = String::new();
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::Skipped);
        assert!(cleared(&s.calls).is_empty());
    }

    #[test]
    fn reports_partial_success_when_one_cache_fails() {
        let s = setup();
        *s.failing.lock().unwrap() = "private".to_string();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(result.measured_bytes, Some(3000));
        assert!(result.message.contains("poetry exited with code 1."), "{}", result.message);
    }

    #[test]
    fn never_passes_a_cache_name_that_is_not_a_plain_name() {
        let s = setup();
        *s.names.lock().unwrap() = "PyPI\n--all:x\n".to_string();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(cleared(&s.calls), ["cache clear PyPI --all --no-interaction"]);
        assert!(result.message.contains("Skipped the cache '--all:x'"), "{}", result.message);
    }

    #[test]
    fn refuses_a_protected_cache_location() {
        let s = setup_reporting(Some(crate::win::user_profile()));
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean the Poetry cache"), "{}", result.message);
        assert!(cleared(&s.calls).is_empty());
    }

    #[test]
    fn plain_cache_names() {
        assert!(is_plain_cache_name("PyPI"));
        assert!(is_plain_cache_name("my_repo.v2-x"));
        assert!(!is_plain_cache_name("--all"));
        assert!(!is_plain_cache_name("a:b"));
        assert!(!is_plain_cache_name(""));
    }
}
