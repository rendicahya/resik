//! NuGet targets (nuget, nuget-legacy), from DeveloperCleanup/NuGet.ps1.
//!
//! nuget uses the .NET SDK
//! (https://learn.microsoft.com/dotnet/core/tools/dotnet-nuget-locals):
//!   dotnet --list-sdks                         read-only; an SDK is required
//!   dotnet nuget locals http-cache --list      read-only; "http-cache: <path>"
//!   dotnet nuget locals http-cache --clear     removes the HTTP cache
//! Only the HTTP cache is cleaned. The global-packages folder is never cleaned,
//! because projects use packages directly from it. The temp folder
//! (NuGetScratch) is left alone because NuGet uses it to coordinate running
//! restores. Verified against Microsoft's documentation only: no .NET SDK was
//! available on the development machine when this target was written.
//!
//! nuget-legacy is %LOCALAPPDATA%\NuGet\Cache, used by NuGet 3.5 and earlier.
//! Its command, "nuget locals packages-cache -clear", exists only in those
//! versions, so Resik deletes the *.nupkg files directly in the folder itself.
//! Current NuGet versions do not use it.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::app_cache;
use crate::cleanup::{self, AgedFileLocation};
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};

const NOT_FOUND: &str = "dotnet was not found on PATH.";

pub struct NuGet {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for NuGet {
    fn default() -> Self {
        NuGet {
            meta: TargetMeta::new(
                "nuget",
                "NuGet HTTP cache",
                Category::Developer,
                Risk::Low,
                "Removes cached NuGet downloads and feed responses by running \"dotnet nuget locals http-cache \
                 --clear\". The global packages folder, which projects use directly, is not touched, nor are SDKs or \
                 runtimes. NuGet downloads packages again when needed.",
            ),
            tools: Tools::default(),
        }
    }
}

/// The path in a "http-cache: <path>" line (also "info : http-cache: <path>").
fn http_cache_value(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    lower.match_indices("http-cache:").find_map(|(start, found)| {
        let at_boundary = lower[..start].chars().next_back().is_none_or(char::is_whitespace);
        let after = &line[start + found.len()..];
        let value = after.trim_start();
        let spaced = after.starts_with(char::is_whitespace);
        (at_boundary && spaced && !value.is_empty()).then_some(value)
    })
}

impl NuGet {
    fn executable(&self) -> Option<PathBuf> {
        self.tools.resolve("dotnet", ".exe")
    }

    fn has_sdk(&self, dotnet: &Path) -> bool {
        let run = self.tools.run(dotnet, &["--list-sdks"], Duration::from_secs(60));
        run.status == RunStatus::Success && run.stdout.lines().any(|line| !line.trim().is_empty())
    }

    fn http_cache_directory(&self, dotnet: &Path) -> Result<String, String> {
        let run = self.tools.run(dotnet, &["nuget", "locals", "http-cache", "--list"], Duration::from_secs(120));
        if run.status != RunStatus::Success {
            return Err(native::failure_message(&run));
        }
        let values: Vec<&str> = run.stdout.lines().filter_map(http_cache_value).collect();
        let [value] = values.as_slice() else {
            return Err(format!("Unexpected output from '{}'.", run.command));
        };
        let cache_dir = value.trim().trim_end_matches('\\').to_string();
        if let Some(issue) = filesystem::safety_issue(&cache_dir) {
            return Err(format!("Refusing to clean the NuGet HTTP cache: {issue}"));
        }
        Ok(cache_dir)
    }
}

impl Target for NuGet {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let Some(dotnet) = self.executable() else { return Ok(Detection::missing(NOT_FOUND)) };
        if !self.has_sdk(&dotnet) {
            return Ok(Detection::missing("No .NET SDK is installed (only a runtime)."));
        }
        Ok(Detection { available: true, details: dotnet.to_string_lossy().into_owned() })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let dotnet = self.executable().ok_or(NOT_FOUND)?;
        Ok(super::measured_analysis(&self.http_cache_directory(&dotnet)?))
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Re-reads and re-validates the folder instead of trusting the analysis.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let dotnet = self.executable().ok_or(NOT_FOUND)?;
        let cache_dir = self.http_cache_directory(&dotnet)?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {cache_dir}; nothing to clean.")));
        }
        Ok(super::tool_clean(&self.tools, &dotnet, &["nuget", "locals", "http-cache", "--clear"], &cache_dir, false))
    }
}

/// `local_app_data` is `None` outside tests.
pub struct NuGetLegacy {
    meta: TargetMeta,
    pub(super) local_app_data: Option<String>,
}

impl Default for NuGetLegacy {
    fn default() -> Self {
        NuGetLegacy {
            meta: TargetMeta::new(
                "nuget-legacy",
                "Old NuGet package cache",
                Category::Developer,
                Risk::Low,
                "Deletes packages in %LOCALAPPDATA%\\NuGet\\Cache, the download cache of NuGet 3.5 and earlier. \
                 Current NuGet versions do not use it, and older ones download packages again when needed.",
            ),
            local_app_data: None,
        }
    }
}

impl NuGetLegacy {
    fn cache_path(&self) -> String {
        let local = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        super::join(&local, r"NuGet\Cache")
    }

    fn location(&self) -> Result<AgedFileLocation, String> {
        let path = app_cache::checked_app_root(&self.cache_path(), "the old NuGet cache")?;
        Ok(AgedFileLocation {
            path,
            before: SystemTime::now(),
            include: vec!["*.nupkg".to_string()],
            recurse: false,
            prune_folders: false,
            allow_protected_root: false,
        })
    }
}

impl Target for NuGetLegacy {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(app_cache::app_root_detection(&self.cache_path(), "old NuGet cache"))
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let size = cleanup::measure_aged_locations(&[self.location()?]);
        Ok(Analysis {
            estimated_bytes: Some(size.bytes),
            details: format!("{} ({} packages)", self.cache_path(), size.files),
        })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        cleanup::measured_aged_deletion(&[self.location()?], "the old NuGet cache", "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::native::NativeRun;
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::test_support::{TempDir, set_age};
    use std::sync::{Arc, Mutex};

    struct Setup {
        _dir: TempDir,
        cache_dir: PathBuf,
        sdks: Arc<Mutex<String>>,
        list: Arc<Mutex<String>>,
        target: NuGet,
        calls: Calls,
    }

    fn setup() -> Setup {
        let dir = TempDir::new();
        dir.file(r"v3-cache\source\list.dat", 1234);
        let cache_dir = dir.path().join("v3-cache");
        let sdks = Arc::new(Mutex::new("8.0.404 [C:\\Program Files\\dotnet\\sdk]\r\n".to_string()));
        let list = Arc::new(Mutex::new(format!("http-cache: {}\\\r\n", cache_dir.display())));
        let (sdks_out, list_out, cleared) = (sdks.clone(), list.clone(), cache_dir.clone());
        let (tools, calls) = fake_tools(&[("dotnet", &[r"C:\fake\dotnet.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            match arguments {
                ["--list-sdks"] => ok.with_stdout(&sdks_out.lock().unwrap()),
                ["nuget", "locals", "http-cache", "--list"] => ok.with_stdout(&list_out.lock().unwrap()),
                [.., "--clear"] => {
                    std::fs::remove_dir_all(&cleared).unwrap();
                    ok
                }
                _ => panic!("unexpected dotnet call {arguments:?}"),
            }
        });
        Setup { _dir: dir, cache_dir, sdks, list, target: NuGet { tools, ..NuGet::default() }, calls }
    }

    #[test]
    fn is_not_detected_without_a_dotnet_sdk() {
        let s = setup();
        *s.sdks.lock().unwrap() = String::new();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::Skipped);
        assert!(result.message.contains("No .NET SDK"), "{}", result.message);
    }

    #[test]
    fn reads_the_location_in_either_output_format() {
        for line in ["http-cache: {0}", "info : http-cache: {0}"] {
            let s = setup();
            *s.list.lock().unwrap() = line.replace("{0}", &s.cache_dir.to_string_lossy());
            let dotnet = PathBuf::from(r"C:\fake\dotnet.exe");
            assert_eq!(s.target.http_cache_directory(&dotnet).unwrap(), s.cache_dir.to_string_lossy(), "{line}");
        }
        assert_eq!(http_cache_value("http-cache:C:\\x"), None);
        assert_eq!(http_cache_value("my-http-cache: C:\\x"), None);
    }

    #[test]
    fn measures_the_http_cache() {
        assert_eq!(analyze_target(&setup().target).estimated_bytes, Some(1234));
    }

    #[test]
    fn clears_only_the_http_cache_never_global_packages() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&s.calls, "--clear")[0][1..], ["nuget", "locals", "http-cache", "--clear"]);
        assert_eq!(result.measured_bytes, Some(1234));
        assert!(calls_with(&s.calls, "global-packages").is_empty());
        assert!(calls_with(&s.calls, "all").is_empty());
    }

    #[test]
    fn refuses_a_protected_location() {
        let s = setup();
        *s.list.lock().unwrap() = format!("http-cache: {}", filesystem::local_app_data());
        let result = clean_target(&s.target, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean the NuGet HTTP cache"), "{}", result.message);
        assert!(calls_with(&s.calls, "--clear").is_empty());
    }

    #[test]
    fn rejects_unexpected_output() {
        let s = setup();
        *s.list.lock().unwrap() = "nothing useful".to_string();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::Failed);
        assert!(
            result.message.contains("Unexpected output from 'dotnet.exe nuget locals http-cache --list'."),
            "{}",
            result.message
        );
    }

    #[test]
    fn legacy_is_not_detected_without_the_folder() {
        let local = TempDir::new();
        let target = NuGetLegacy { local_app_data: Some(local.str()), ..NuGetLegacy::default() };
        assert!(analyze_target(&target).message.starts_with("Not detected:"));
    }

    #[test]
    fn legacy_deletes_only_the_packages_in_the_folder() {
        let local = TempDir::new();
        set_age(&local.file(r"NuGet\Cache\a.1.0.nupkg", 600), 1);
        let readme = local.file(r"NuGet\Cache\readme.txt", 100);
        let current = local.file(r"NuGet\v3-cache\b.nupkg", 100);
        let target = NuGetLegacy { local_app_data: Some(local.str()), ..NuGetLegacy::default() };
        assert_eq!(analyze_target(&target).estimated_bytes, Some(600));
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(600));
        assert!(readme.exists() && current.exists());
    }
}
