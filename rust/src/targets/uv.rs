//! uv cache target (uv), from DeveloperCleanup/Uv.ps1
//! (https://docs.astral.sh/uv/concepts/cache/).
//!
//! Uses uv's own commands, verified against uv 0.11:
//!   uv cache dir                           read-only; prints the cache directory
//!   uv cache clean --cache-dir <dir>       removes the cache directory
//! The validated directory is passed back with --cache-dir so uv cleans
//! exactly the directory Resik checked. "uv cache size" is not used because uv
//! marks it as experimental; Resik measures the directory itself.
//!
//! Before cleaning, the directory must pass the path safety check and contain
//! the CACHEDIR.TAG file that uv writes to its cache root.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::{self, Tools};

const NOT_FOUND: &str = "uv was not found on PATH.";

/// True when `path` holds a CACHEDIR.TAG file with the standard signature
/// (https://bford.info/cachedir/).
pub fn has_cache_dir_tag(path: &str) -> bool {
    let Ok(file) = std::fs::File::open(Path::new(path).join("CACHEDIR.TAG")) else { return false };
    let mut first = String::new();
    BufReader::new(file).read_line(&mut first).is_ok()
        && first.starts_with("Signature: 8a477f597d28d172789f06886806bc55")
}

/// Why the reported cache directory must not be cleaned, or `None`.
pub fn cache_issue(path: &str) -> Option<String> {
    if let Some(issue) = filesystem::safety_issue(path) {
        return Some(format!("Refusing to clean the uv cache: {issue}"));
    }
    let item = Path::new(path);
    if item.is_dir() {
        if !has_cache_dir_tag(path) {
            return Some(format!(
                "Refusing to clean '{path}': it has no CACHEDIR.TAG file, so it does not look like a uv cache."
            ));
        }
    } else if item.exists() {
        return Some(format!("Refusing to clean '{path}': it is not a directory."));
    }
    None
}

pub struct Uv {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Uv {
    fn default() -> Self {
        Uv {
            meta: TargetMeta::new(
                "uv",
                "uv cache",
                Category::Developer,
                Risk::Low,
                "Removes everything in the uv cache by running \"uv cache clean\". Projects and virtual environments \
                 are not deleted, but environments created with --link-mode=symlink point into the cache and stop \
                 working. uv downloads or rebuilds packages again when it next needs them.",
            ),
            tools: Tools::default(),
        }
    }
}

impl Uv {
    /// uv and its validated cache directory, read again on every call.
    fn cache(&self) -> Result<(PathBuf, String), String> {
        let uv = self.tools.resolve("uv", ".exe").ok_or(NOT_FOUND)?;
        let cache_dir = native::single_line(&self.tools.run(&uv, &["cache", "dir"], Duration::from_secs(60)))?;
        if let Some(issue) = cache_issue(&cache_dir) {
            return Err(issue);
        }
        Ok((uv, cache_dir))
    }
}

impl Target for Uv {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("uv", ".exe") {
            Some(uv) => Detection { available: true, details: uv.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_uv, cache_dir) = self.cache()?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(Analysis { estimated_bytes: Some(0), details: format!("No cache at {cache_dir}") });
        }
        let size = filesystem::measure_directory(Path::new(&cache_dir));
        let mut details = format!("{cache_dir} ({} files)", size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the cache directory instead of trusting the
    /// earlier analysis, because configuration could have changed in between.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (uv, cache_dir) = self.cache()?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {cache_dir}; nothing to clean.")));
        }
        // A large cache can take a while to delete, and uv waits while
        // another uv process holds the cache.
        let arguments = ["cache", "clean", "--cache-dir", cache_dir.as_str()];
        let mut command = MeasuredCommand::new(&uv, &arguments);
        command.measure_paths = vec![PathBuf::from(&cache_dir)];
        command.timeout = Duration::from_secs(1800);
        command.runner = self.tools.runner();
        Ok(command.run())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::catalog;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::native::{NativeRun, RunStatus};
    use crate::test_support::{TempDir, junction};
    use std::sync::{Arc, Mutex};

    const FAKE_UV: &str = r"C:\fake\uv.exe";

    /// A cache folder that looks like one uv created.
    fn fake_cache(path: &Path, tag: bool) {
        std::fs::create_dir_all(path.join("wheels-v6")).unwrap();
        std::fs::write(path.join(r"wheels-v6\pkg.whl"), vec![0u8; 4096]).unwrap();
        if tag {
            std::fs::write(path.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\r\n").unwrap();
        }
    }

    type Answer = Arc<Mutex<Box<dyn Fn(&Path, &[&str]) -> NativeRun + Send + Sync>>>;

    /// uv reports `cache_dir`; "uv cache clean" deletes it unless `clean`
    /// is replaced.
    fn setup(cache_dir: &str) -> (Uv, Calls, Answer, Answer) {
        let reported = cache_dir.to_string();
        let dir: Answer = Arc::new(Mutex::new(Box::new(move |file, arguments| {
            NativeRun::fake(file, arguments, RunStatus::Success, "").with_stdout(&format!("{reported}\r\n"))
        })));
        let removed = cache_dir.to_string();
        let clean: Answer = Arc::new(Mutex::new(Box::new(move |file, arguments| {
            let _ = std::fs::remove_dir_all(&removed);
            NativeRun::fake(file, arguments, RunStatus::Success, "")
        })));
        let (dir_answer, clean_answer) = (dir.clone(), clean.clone());
        let (tools, calls) = fake_tools(&[("uv", &[FAKE_UV])], move |file, arguments| {
            if arguments == ["cache", "dir"] {
                dir_answer.lock().unwrap()(file, arguments)
            } else {
                clean_answer.lock().unwrap()(file, arguments)
            }
        });
        (Uv { tools, ..Uv::default() }, calls, dir, clean)
    }

    fn temp_cache() -> (TempDir, String) {
        let temp = TempDir::new();
        let cache = temp.path().join("cache").to_string_lossy().into_owned();
        (temp, cache)
    }

    #[test]
    fn is_registered_in_the_catalog_with_a_clean_operation() {
        let catalog = catalog::targets();
        let uv = catalog.iter().find(|t| t.meta().id == "uv").unwrap();
        assert!(uv.can_clean());
        assert_eq!(uv.meta().category, Category::Developer);
    }

    #[test]
    fn is_not_detected_when_uv_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        let result = analyze_target(&Uv { tools, ..Uv::default() });
        assert_eq!(result.status, Status::Skipped);
        assert!(result.message.contains("uv was not found on PATH"));
    }

    #[test]
    fn measures_the_cache_that_uv_reports_without_cleaning_it() {
        let (_temp, cache) = temp_cache();
        fake_cache(Path::new(&cache), true);
        let (target, calls, _, _) = setup(&cache);
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        let tag = std::fs::metadata(Path::new(&cache).join("CACHEDIR.TAG")).unwrap().len();
        assert_eq!(result.estimated_bytes, Some(4096 + tag));
        assert_eq!(result.message, format!("{cache} (2 files)"));
        assert!(calls_with(&calls, "clean").is_empty());
        assert!(Path::new(&cache).join(r"wheels-v6\pkg.whl").exists());
    }

    #[test]
    fn reports_zero_when_the_cache_does_not_exist() {
        let (_temp, cache) = temp_cache();
        let (target, _, _, _) = setup(&cache);
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(0));
    }

    #[test]
    fn fails_when_uv_cache_dir_fails() {
        let (_temp, cache) = temp_cache();
        let (target, _, dir, _) = setup(&cache);
        *dir.lock().unwrap() = Box::new(|file, arguments| {
            NativeRun::failed(
                file,
                arguments,
                RunStatus::NonZeroExit,
                "uv cache dir exited with code 2.",
                "error: bad config",
            )
        });
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.ends_with("exited with code 2. error: bad config"), "{}", result.message);
    }

    #[test]
    fn fails_when_uv_cache_dir_prints_something_unexpected() {
        let (_temp, cache) = temp_cache();
        let (target, _, dir, _) = setup(&cache);
        *dir.lock().unwrap() = Box::new(|file, arguments| {
            NativeRun::fake(file, arguments, RunStatus::Success, "").with_stdout("one\ntwo")
        });
        assert_eq!(analyze_target(&target).status, Status::Failed);
    }

    #[test]
    fn runs_uv_cache_clean_on_the_validated_directory_and_measures_the_result() {
        let (_temp, cache) = temp_cache();
        fake_cache(Path::new(&cache), true);
        let (target, calls, _, _) = setup(&cache);
        let result = clean_target(&target, Some(1), CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "clean"), [vec![FAKE_UV, "cache", "clean", "--cache-dir", cache.as_str()]]);
        assert!(result.measured_bytes.unwrap() > 4095);
        assert_eq!(result.estimated_bytes, Some(1));
        assert!(result.free_space_change_bytes.is_some());
        assert!(calls_with(&calls, "--force").is_empty());
    }

    #[test]
    fn skips_when_there_is_no_cache() {
        let (_temp, cache) = temp_cache();
        let (target, calls, _, _) = setup(&cache);
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn refuses_a_directory_without_cachedir_tag() {
        let (_temp, cache) = temp_cache();
        fake_cache(Path::new(&cache), false);
        let (target, calls, _, _) = setup(&cache);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("no CACHEDIR.TAG file"), "{}", result.message);
        assert!(calls_with(&calls, "clean").is_empty());
        assert!(Path::new(&cache).join(r"wheels-v6\pkg.whl").exists());
    }

    #[test]
    fn refuses_a_protected_location_such_as_the_user_profile() {
        let (target, calls, _, _) = setup(&crate::win::user_profile());
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(
            result.message.contains("Refusing to clean the uv cache") && result.message.contains("protected"),
            "{}",
            result.message
        );
        assert!(calls_with(&calls, "clean").is_empty());
    }

    #[test]
    fn refuses_a_junction() {
        let (temp, cache) = temp_cache();
        let real = temp.path().join("real");
        fake_cache(&real, true);
        junction(Path::new(&cache), &real);
        let (target, calls, _, _) = setup(&cache);
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Failed);
        assert!(calls_with(&calls, "clean").is_empty());
        std::fs::remove_dir(&cache).unwrap();
    }

    #[test]
    fn reports_a_failed_uv_cache_clean_with_its_error_output() {
        let (_temp, cache) = temp_cache();
        fake_cache(Path::new(&cache), true);
        let (target, _, _, clean) = setup(&cache);
        *clean.lock().unwrap() = Box::new(|file, arguments| {
            NativeRun::failed(
                file,
                arguments,
                RunStatus::NonZeroExit,
                "uv cache clean exited with code 2.",
                "error: in use",
            )
        });
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.ends_with("exited with code 2. error: in use"), "{}", result.message);
        assert_eq!(result.measured_bytes, Some(0));
    }

    #[test]
    fn reports_partial_success_when_uv_fails_after_removing_some_files() {
        let (_temp, cache) = temp_cache();
        fake_cache(Path::new(&cache), true);
        let (target, _, _, clean) = setup(&cache);
        let wheels = Path::new(&cache).join("wheels-v6");
        *clean.lock().unwrap() = Box::new(move |file, arguments| {
            std::fs::remove_dir_all(&wheels).unwrap();
            NativeRun::failed(
                file,
                arguments,
                RunStatus::TimedOut,
                "uv cache clean did not finish within 1800 seconds and was stopped.",
                "",
            )
        });
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(result.measured_bytes, Some(4096));
    }

    #[test]
    fn re_reads_the_cache_directory_at_cleanup_time() {
        let (_temp, cache) = temp_cache();
        fake_cache(Path::new(&cache), true);
        let (target, calls, _, _) = setup(&cache);
        clean_target(&target, None, CleanContext::default());
        assert_eq!(calls_with(&calls, "dir").len(), 1);
    }

    /// Runs the installed uv against a throwaway cache only.
    #[test]
    fn cleans_a_temporary_cache_with_the_real_uv() {
        let Some(uv) = native::resolve_executable("uv", ".exe") else { return };
        let temp = TempDir::new();
        let cache = temp.path().join("real-uv-cache");
        fake_cache(&cache, true);
        let cache = cache.to_string_lossy().into_owned();
        // SAFETY: only uv reads UV_CACHE_DIR, and the other uv tests never
        // start the real uv.
        unsafe { std::env::set_var("UV_CACHE_DIR", &cache) };
        let target = Uv { tools: Tools { real: true, ..Tools::default() }, ..Uv::default() };
        // Guard: never continue unless uv itself points at the test cache.
        let reported = native::single_line(&native::run(&uv, &["cache", "dir"], Duration::from_secs(60), None));
        if reported.as_deref() != Ok(cache.as_str()) {
            unsafe { std::env::remove_var("UV_CACHE_DIR") };
            panic!("uv does not use the test cache: {reported:?}");
        }
        let result = clean_target(&target, None, CleanContext::default());
        unsafe { std::env::remove_var("UV_CACHE_DIR") };
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert!(result.measured_bytes.unwrap() > 4095);
    }
}
