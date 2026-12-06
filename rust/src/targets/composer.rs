//! Composer cache target (composer), from DeveloperCleanup/Composer.ps1
//! (https://getcomposer.org/doc/03-cli.md#clear-cache-clearcache-cc).
//!
//! Uses Composer's own commands:
//!   composer global config <key> --absolute     read-only; prints a cache directory
//!   composer global clear-cache --no-interaction
//!                                               empties cache-vcs-dir, cache-repo-dir,
//!                                               cache-files-dir, and cache-dir
//! "global" runs both in COMPOSER_HOME, so a composer.json in the current
//! directory cannot change which caches are read and cleared. cache-dir
//! defaults to %LOCALAPPDATA%\Composer (COMPOSER_CACHE_DIR overrides it) and
//! the other three default to folders inside it. A cache set to "nul" is
//! disabled and skipped by Composer, and by Resik.
//! Verified against Composer's documentation and its source
//! (src/Composer/Command/ClearCacheCommand.php) only: Composer was not
//! installed on the development machine. Composer ships as composer.bat
//! (Composer-Setup) or a .cmd shim (Scoop), so only fixed arguments are
//! passed to it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;
use crate::util::{eq_ignore_case, starts_with_ignore_case};

const NOT_FOUND: &str = "composer was not found on PATH.";
const KEYS: [&str; 4] = ["cache-dir", "cache-files-dir", "cache-repo-dir", "cache-vcs-dir"];

pub struct Composer {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Composer {
    fn default() -> Self {
        Composer {
            meta: TargetMeta::new(
                "composer",
                "Composer cache",
                Category::Developer,
                Risk::Low,
                "Empties Composer's cache (downloaded packages, repository metadata, and VCS clones) by running \
                 \"composer global clear-cache\". vendor folders and projects are not touched; Composer downloads \
                 packages again when it next needs them.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Composer {
    fn executable(&self) -> Option<PathBuf> {
        self.tools.resolve("composer", ".bat").or_else(|| self.tools.resolve("composer", ".cmd"))
    }

    /// The validated cache folders that "composer clear-cache" empties,
    /// cache-dir first and without folders that are inside another.
    fn cache_folders(&self, composer: &Path) -> Result<Vec<String>, String> {
        let mut folders: Vec<String> = Vec::new();
        for key in KEYS {
            let value = super::tool_line(
                &self.tools,
                composer,
                &["global", "config", key, "--absolute", "--no-interaction"],
                false,
            )?;
            if eq_ignore_case(&value, "nul") || value == "/dev/null" {
                continue;
            }
            let path = filesystem::expand_configured_path(&value).trim_end_matches('\\').to_string();
            if let Some(issue) = filesystem::safety_issue(&path) {
                return Err(format!("Refusing to clean the Composer cache ({key}): {issue}"));
            }
            let path = crate::util::full_path(&path).unwrap_or(path);
            let inside = folders
                .iter()
                .any(|folder| eq_ignore_case(&path, folder) || starts_with_ignore_case(&path, &format!("{folder}\\")));
            if !inside {
                folders.push(path);
            }
        }
        Ok(folders)
    }
}

impl Target for Composer {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.executable() {
            Some(composer) => Detection { available: true, details: composer.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let composer = self.executable().ok_or(NOT_FOUND)?;
        let folders = self.cache_folders(&composer)?;
        if folders.is_empty() {
            return Ok(Analysis { estimated_bytes: Some(0), details: "The Composer cache is disabled.".to_string() });
        }
        let paths: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
        let size = filesystem::measure_path_set(&paths);
        Ok(Analysis { estimated_bytes: Some(size.bytes), details: super::size_details(&folders.join(", "), &size) })
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the cache folders instead of trusting the
    /// earlier analysis, because configuration could have changed in between.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let composer = self.executable().ok_or(NOT_FOUND)?;
        let existing: Vec<PathBuf> =
            self.cache_folders(&composer)?.iter().map(PathBuf::from).filter(|p| p.is_dir()).collect();
        if existing.is_empty() {
            return Ok(CleanOutcome::skipped("No Composer cache to clean."));
        }
        let arguments = ["global", "clear-cache", "--no-interaction"];
        let mut command = MeasuredCommand::new(&composer, &arguments);
        command.measure_paths = existing;
        command.timeout = Duration::from_secs(1800);
        command.runner = self.tools.runner();
        Ok(command.run())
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
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Config = Arc<Mutex<HashMap<&'static str, String>>>;

    struct Setup {
        temp: TempDir,
        config: Config,
        clean_fails: Arc<Mutex<bool>>,
        target: Composer,
        calls: Calls,
    }

    fn setup() -> Setup {
        let temp = TempDir::new();
        temp.file(r"composer\files\vendor\pkg\a.zip", 3000);
        temp.file(r"composer\repo\packagist\b.json", 1000);
        let cache = temp.path().join("composer").to_string_lossy().replace('\\', "/");
        let config: Config = Arc::new(Mutex::new(HashMap::from([
            ("cache-dir", cache.clone()),
            ("cache-files-dir", format!("{cache}/files")),
            ("cache-repo-dir", format!("{cache}/repo")),
            ("cache-vcs-dir", format!("{cache}/vcs")),
        ])));
        let clean_fails = Arc::new(Mutex::new(false));
        let (read, fails, folder) = (config.clone(), clean_fails.clone(), temp.path().join("composer"));
        let (mut tools, calls) = fake_tools(&[], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["global", "config", key, ..] => ok.with_stdout(&format!("{}\n", read.lock().unwrap()[key])),
                ["global", "clear-cache", ..] if *fails.lock().unwrap() => {
                    NativeRun::failed(file, arguments, RunStatus::NonZeroExit, "composer.bat exited with code 1.", "")
                }
                ["global", "clear-cache", ..] => {
                    for entry in std::fs::read_dir(&folder).unwrap() {
                        std::fs::remove_dir_all(entry.unwrap().path()).unwrap();
                    }
                    ok
                }
                _ => panic!("unexpected composer call {arguments:?}"),
            }
        });
        tools.resolve = Some(Box::new(|name, extension| {
            if name == "composer" && extension == ".bat" {
                vec![PathBuf::from(r"C:\fake\composer.bat")]
            } else {
                Vec::new()
            }
        }));
        Setup { temp, config, clean_fails, target: Composer { tools, ..Composer::default() }, calls }
    }

    #[test]
    fn is_not_detected_when_composer_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Composer { tools, ..Composer::default() }).status, Status::Skipped);
    }

    #[test]
    fn also_finds_a_composer_cmd_shim() {
        let (mut tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        tools.resolve = Some(Box::new(|name, extension| {
            if name == "composer" && extension == ".cmd" {
                vec![PathBuf::from(r"C:\fake\composer.cmd")]
            } else {
                Vec::new()
            }
        }));
        assert_eq!(Composer { tools, ..Composer::default() }.detect().unwrap().details, r"C:\fake\composer.cmd");
    }

    #[test]
    fn reads_the_cache_folders_through_composer_global_config_and_measures_them_once() {
        let s = setup();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(4000));
        let reads: Vec<String> = calls_with(&s.calls, "cache-dir").iter().map(|c| c[1..].join(" ")).collect();
        assert_eq!(reads, ["global config cache-dir --absolute --no-interaction"]);
        assert!(calls_with(&s.calls, "clear-cache").is_empty());
    }

    #[test]
    fn runs_composer_global_clear_cache() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&s.calls, "clear-cache")[0][1..], ["global", "clear-cache", "--no-interaction"]);
        assert_eq!(result.measured_bytes, Some(4000));
    }

    #[test]
    fn also_measures_a_cache_folder_outside_cache_dir() {
        let s = setup();
        s.temp.file(r"vcs-elsewhere\clone\c", 500);
        let elsewhere = s.temp.path().join("vcs-elsewhere").to_string_lossy().into_owned();
        s.config.lock().unwrap().insert("cache-vcs-dir", elsewhere);
        assert_eq!(analyze_target(&s.target).estimated_bytes, Some(4500));
    }

    #[test]
    fn skips_a_disabled_cache() {
        let s = setup();
        for value in s.config.lock().unwrap().values_mut() {
            *value = "nul".to_string();
        }
        assert_eq!(analyze_target(&s.target).message, "The Composer cache is disabled.");
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&s.calls, "clear-cache").is_empty());
    }

    #[test]
    fn refuses_a_protected_cache_location() {
        let s = setup();
        s.config.lock().unwrap().insert("cache-repo-dir", crate::win::user_profile());
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean the Composer cache (cache-repo-dir)"), "{}", result.message);
        assert!(calls_with(&s.calls, "clear-cache").is_empty());
    }

    #[test]
    fn reports_a_failed_clear_cache() {
        let s = setup();
        *s.clean_fails.lock().unwrap() = true;
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("exited with code 1."), "{}", result.message);
    }
}
