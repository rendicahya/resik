//! Dart and Flutter pub cache target (dart), from DeveloperCleanup/Dart.ps1
//! (https://dart.dev/tools/pub/cmd/pub-cache).
//!
//!   dart pub cache clean --force    removes the whole pub cache (PUB_CACHE)
//!
//! Dart has no command that prints the cache location, so Resik reads it the
//! way pub does (lib/src/system_cache.dart): PUB_CACHE when set, otherwise
//! %LOCALAPPDATA%\Pub\Cache. --force skips pub's own "Are you sure?"
//! question; Resik asks before cleaning. The cache also holds packages
//! activated with "dart pub global activate", which are removed too, so the
//! target is Medium risk. Flutter installs put dart.bat on PATH instead of
//! dart.exe; its arguments are plain tokens. "pub cache clean" needs Dart 2.14
//! or later.
//! Verified against Dart's documentation and pub's source only: Dart was not
//! installed on the development machine.

use std::path::{Path, PathBuf};

use super::Env;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;

const NOT_FOUND: &str = "dart was not found on PATH.";

pub struct Dart {
    meta: TargetMeta,
    pub(super) tools: Tools,
    pub(super) env: Env,
    pub(super) local_app_data: Option<String>,
}

impl Default for Dart {
    fn default() -> Self {
        Dart {
            meta: TargetMeta::new(
                "dart",
                "Dart and Flutter pub cache",
                Category::Developer,
                Risk::Medium,
                "Removes every downloaded Dart and Flutter package (PUB_CACHE) by running \"dart pub cache clean \
                 --force\", including tools activated with \"dart pub global activate\". Projects are not touched, \
                 but each needs \"dart pub get\" or \"flutter pub get\" again, which fails while offline.",
            ),
            tools: Tools::default(),
            env: Env::default(),
            local_app_data: None,
        }
    }
}

impl Dart {
    fn executable(&self) -> Option<PathBuf> {
        self.tools.resolve("dart", ".exe").or_else(|| self.tools.resolve("dart", ".bat"))
    }

    /// The validated pub cache folder.
    fn cache_directory(&self) -> Result<String, String> {
        // Windows cannot store an empty environment variable, so empty means
        // unset.
        let cache_dir = match self.env.var("PUB_CACHE") {
            Some(configured) if configured.trim().is_empty() => {
                return Err("Refusing to clean the pub cache: PUB_CACHE is blank.".to_string());
            }
            Some(configured) => filesystem::expand_configured_path(&configured),
            None => {
                let local = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
                super::join(&local, r"Pub\Cache")
            }
        };
        let cache_dir = cache_dir.trim_end_matches('\\').to_string();
        if let Some(issue) = filesystem::safety_issue(&cache_dir) {
            return Err(format!("Refusing to clean the pub cache: {issue}"));
        }
        Ok(cache_dir)
    }
}

impl Target for Dart {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.executable() {
            Some(dart) => Detection { available: true, details: dart.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let cache_dir = self.cache_directory()?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(Analysis { estimated_bytes: Some(0), details: format!("No pub cache at {cache_dir}.") });
        }
        Ok(super::measured_analysis(&cache_dir))
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the folder instead of trusting the analysis.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let dart = self.executable().ok_or(NOT_FOUND)?;
        let cache_dir = self.cache_directory()?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No pub cache at {cache_dir}; nothing to clean.")));
        }
        Ok(super::tool_clean(&self.tools, &dart, &["pub", "cache", "clean", "--force"], &cache_dir, true))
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

    /// The default cache in <temp>\Pub\Cache; the fake clean empties the
    /// folder in `root`.
    fn setup(dart_exe: bool) -> (TempDir, Arc<Mutex<String>>, Dart, Calls) {
        let local = TempDir::new();
        local.file(r"Pub\Cache\hosted\pub.dev\http-1.2.0\lib\http.dart", 2500);
        let root = Arc::new(Mutex::new(local.path().join(r"Pub\Cache").to_string_lossy().into_owned()));
        let cleaned = root.clone();
        let (mut tools, calls) = fake_tools(&[], move |file, arguments| {
            assert_eq!(arguments, ["pub", "cache", "clean", "--force"]);
            let folder = cleaned.lock().unwrap().clone();
            std::fs::remove_dir_all(&folder).unwrap();
            std::fs::create_dir(&folder).unwrap();
            NativeRun::fake(file, arguments, RunStatus::Success, "")
                .with_stdout(&format!("Removing pub cache directory {folder}."))
        });
        tools.resolve = Some(Box::new(move |name, extension| match (name, extension, dart_exe) {
            ("dart", ".exe", true) => vec![PathBuf::from(r"C:\fake\dart.exe")],
            ("dart", ".bat", false) => vec![PathBuf::from(r"C:\fake\flutter\bin\dart.bat")],
            _ => Vec::new(),
        }));
        let target = Dart { tools, env: Env::fake(&[]), local_app_data: Some(local.str()), ..Dart::default() };
        (local, root, target, calls)
    }

    #[test]
    fn is_medium_risk() {
        assert_eq!(Dart::default().meta.risk, Risk::Medium);
    }

    #[test]
    fn is_not_detected_when_dart_is_missing() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&Dart { tools, ..Dart::default() }).status, Status::Skipped);
    }

    #[test]
    fn uses_the_flutter_dart_bat_when_there_is_no_dart_exe() {
        let (_local, _root, target, calls) = setup(false);
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Success);
        assert_eq!(calls.lock().unwrap()[0][0], r"C:\fake\flutter\bin\dart.bat");
    }

    #[test]
    fn measures_the_default_cache_in_localappdata_without_cleaning_it() {
        let (_local, _root, target, calls) = setup(true);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(2500));
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn runs_dart_pub_cache_clean_force_in_the_user_profile_folder() {
        let (_local, _root, target, calls) = setup(true);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "--force").len(), 1);
        assert_eq!(working_directories(), [Some(crate::native::tool_working_directory())]);
        assert_eq!(result.measured_bytes, Some(2500));
    }

    #[test]
    fn uses_pub_cache_when_it_is_set() {
        let (local, root, target, _calls) = setup(true);
        let custom = TempDir::new();
        custom.file(r"git\x", 400);
        *root.lock().unwrap() = custom.str();
        let target = Dart { env: Env::fake(&[("PUB_CACHE", &custom.str())]), ..target };
        assert_eq!(analyze_target(&target).estimated_bytes, Some(400));
        assert_eq!(clean_target(&target, None, CleanContext::default()).measured_bytes, Some(400));
        assert!(local.path().join(r"Pub\Cache\hosted").exists());
    }

    #[test]
    fn reports_a_missing_cache_as_empty_and_skips_cleanup() {
        let (local, _root, target, calls) = setup(true);
        std::fs::remove_dir_all(local.path().join(r"Pub\Cache")).unwrap();
        assert_eq!(analyze_target(&target).estimated_bytes, Some(0));
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn refuses_a_protected_or_blank_pub_cache() {
        let (_local, _root, target, calls) = setup(true);
        let target = Dart { env: Env::fake(&[("PUB_CACHE", &crate::win::user_profile())]), ..target };
        let result = clean_target(&target, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean the pub cache"), "{}", result.message);
        let target = Dart { env: Env::fake(&[("PUB_CACHE", "  ")]), ..target };
        assert!(analyze_target(&target).message.contains("PUB_CACHE is blank"));
        assert!(calls.lock().unwrap().is_empty());
    }
}
