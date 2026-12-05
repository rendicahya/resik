//! Delivery Optimization cache target (delivery-optimization), from
//! WindowsCleanup/DeliveryOptimization.ps1
//! (https://learn.microsoft.com/windows/deployment/do/waas-delivery-optimization-monitor).
//!
//! Delivery Optimization keeps the Windows Update, Microsoft Store and Office
//! files it downloaded so it can share them with other PCs. Windows' own
//! DeliveryOptimization PowerShell module (Windows 10 1903 and later; checked
//! against module version 1.0.3.0) provides:
//!   Get-DeliveryOptimizationStatus      lists the cached files (read-only)
//!   Delete-DeliveryOptimizationCache -Force
//! Resik runs them in Windows PowerShell (powershell.exe in System32, with
//! -NoProfile and -NonInteractive), with fixed scripts that take no input.
//! The module is signed and part of Windows, and it loads even when the
//! execution policy is Restricted (checked by hand). The delete cmdlet keeps
//! pinned files unless -IncludePinnedFiles is passed, which Resik never does,
//! so the estimate counts only files that are not pinned. Cleanup is skipped
//! while a file is still downloading, so an update in progress is not
//! interrupted. Neither cmdlet needs administrator rights. The delete cmdlet
//! prints its own messages with Write-Host, and the status cmdlet warns "No
//! active Delivery Optimization download or upload jobs" when the cache is
//! empty; both are discarded.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::native::{self, RunStatus};
use crate::win;

/// One file in the cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CachedFile {
    pub bytes: u64,
    pub pinned: bool,
    pub downloading: bool,
}

/// The removable (not pinned) files.
#[derive(Clone, Copy, Debug, Default)]
struct CacheSize {
    bytes: u64,
    files: u64,
    pinned: u64,
    downloading: u64,
}

fn measure(files: &[CachedFile]) -> CacheSize {
    let mut size = CacheSize::default();
    for file in files {
        if file.pinned {
            size.pinned += 1;
        } else {
            size.bytes += file.bytes;
            size.files += 1;
            if file.downloading {
                size.downloading += 1;
            }
        }
    }
    size
}

// Each script sets UTF-8 output, so messages in any language arrive intact,
// and writes the error message alone to stderr with exit code 1.
const PROLOGUE: &str = "$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = [Text.Encoding]::UTF8; try { ";
const EPILOGUE: &str = " } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }";

/// One line per file: size in cache, 1 when pinned, and the status name.
const LIST_SCRIPT: &str = "Get-DeliveryOptimizationStatus -ErrorAction Stop -WarningAction SilentlyContinue | \
     ForEach-Object { '{0}|{1}|{2}' -f $_.FileSizeInCache, [int][bool]$_.IsPinned, $_.Status }";
const DELETE_SCRIPT: &str =
    "Delete-DeliveryOptimizationCache -Force -ErrorAction Stop -WarningAction SilentlyContinue 6>$null";
const FOLDER_SCRIPT: &str = "(Get-DOConfig -Verbose -ErrorAction Stop 4>$null).WorkingDirectory";

/// Reads the lines `LIST_SCRIPT` prints.
fn parse_files(output: &str) -> Result<Vec<CachedFile>, String> {
    let mut files = Vec::new();
    for line in output.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split('|').collect();
        let (Some(bytes), Some(pinned), Some(status)) = (parts.first(), parts.get(1), parts.get(2)) else {
            return Err(format!("Unexpected output from Get-DeliveryOptimizationStatus: {line}"));
        };
        let Ok(bytes) = bytes.parse::<u64>() else {
            return Err(format!("Unexpected output from Get-DeliveryOptimizationStatus: {line}"));
        };
        files.push(CachedFile { bytes, pinned: *pinned == "1", downloading: *status == "Downloading" });
    }
    Ok(files)
}

fn powershell() -> PathBuf {
    Path::new(&win::system_folder()).join(r"WindowsPowerShell\v1.0\powershell.exe")
}

fn module_manifest() -> PathBuf {
    Path::new(&win::system_folder())
        .join(r"WindowsPowerShell\v1.0\Modules\DeliveryOptimization\DeliveryOptimization.psd1")
}

/// Runs one of the fixed scripts; stdout on success, else the error message.
fn run_script(script: &str, timeout: Duration) -> Result<String, String> {
    let command = format!("{PROLOGUE}{script}{EPILOGUE}");
    let run = native::run(&powershell(), &["-NoProfile", "-NonInteractive", "-Command", &command], timeout, None);
    if run.status == RunStatus::Success {
        return Ok(run.stdout);
    }
    let reason = run.stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    if run.status == RunStatus::NonZeroExit && !reason.is_empty() {
        return Err(reason);
    }
    Err(native::failure_message(&run))
}

type FileLister = Box<dyn Fn() -> Result<Vec<CachedFile>, String> + Send + Sync>;
type Clearer = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// The fields other than `meta` are `None` outside tests.
pub struct DeliveryOptimization {
    meta: TargetMeta,
    available: Option<bool>,
    files: Option<FileLister>,
    clear: Option<Clearer>,
    /// Where free space is read.
    drive: Option<String>,
}

impl Default for DeliveryOptimization {
    fn default() -> Self {
        DeliveryOptimization {
            meta: TargetMeta::new(
                "delivery-optimization",
                "Delivery Optimization cache",
                Category::Windows,
                Risk::Low,
                "Deletes the Windows Update, Microsoft Store, and Office downloads that Delivery Optimization keeps \
                 to share with other PCs, by running \"Delete-DeliveryOptimizationCache -Force\". Pinned files are \
                 kept. Windows downloads files again if it needs them.",
            ),
            available: None,
            files: None,
            clear: None,
            drive: None,
        }
    }
}

impl DeliveryOptimization {
    fn is_available(&self) -> bool {
        self.available.unwrap_or_else(|| powershell().is_file() && module_manifest().is_file())
    }

    fn files(&self) -> Result<Vec<CachedFile>, String> {
        match &self.files {
            Some(files) => files(),
            None => parse_files(&run_script(LIST_SCRIPT, Duration::from_secs(300))?),
        }
    }

    fn clear(&self) -> Result<(), String> {
        match &self.clear {
            Some(clear) => clear(),
            None => run_script(DELETE_SCRIPT, Duration::from_secs(1800)).map(|_| ()),
        }
    }

    /// The root of the drive that holds the cache, for the free-space
    /// reading; the system drive when Windows does not say.
    fn drive(&self) -> String {
        if let Some(drive) = &self.drive {
            return drive.clone();
        }
        let folder = run_script(FOLDER_SCRIPT, Duration::from_secs(300)).unwrap_or_default();
        let folder = folder.trim();
        let bytes = folder.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
            return folder[..3].to_string();
        }
        format!(r"{}\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string()))
    }
}

impl Target for DeliveryOptimization {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        if !self.is_available() {
            return Ok(Detection::missing("The DeliveryOptimization PowerShell module was not found."));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let cache = measure(&self.files()?);
        let mut details = format!("{} file(s) in the Delivery Optimization cache", cache.files);
        if cache.pinned > 0 {
            details.push_str(&format!("; {} pinned file(s) are kept", cache.pinned));
        }
        if cache.downloading > 0 {
            details.push_str(&format!("; {} file(s) are still downloading, so cleanup will wait", cache.downloading));
        }
        Ok(Analysis { estimated_bytes: Some(cache.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let before = measure(&self.files()?);
        if before.files == 0 {
            return Ok(CleanOutcome::skipped("The Delivery Optimization cache is already empty."));
        }
        if before.downloading > 0 {
            return Ok(CleanOutcome::skipped(
                "Windows is still downloading through Delivery Optimization; try again when the download finishes.",
            ));
        }

        let free_at = self.drive();
        let free_before = win::free_space(&free_at);
        println!("Running: Delete-DeliveryOptimizationCache -Force");
        let failure = self.clear().err();
        let after = measure(&self.files()?);
        let free_after = win::free_space(&free_at);

        let (status, details) = if after.files == 0 {
            let mut details = format!("Deleted {} file(s) from the Delivery Optimization cache.", before.files);
            if after.pinned > 0 {
                details.push_str(&format!(" Kept {} pinned file(s).", after.pinned));
            }
            (Status::Success, details)
        } else {
            let status = if after.files < before.files { Status::PartialSuccess } else { Status::Failed };
            let mut details = format!("{} file(s) are still in the Delivery Optimization cache", after.files);
            if let Some(failure) = failure {
                details.push_str(&format!(": {failure}"));
            }
            (status, details)
        };
        Ok(CleanOutcome {
            status,
            details,
            measured_bytes: Some(cleanup::signed(before.bytes) - cleanup::signed(after.bytes)),
            free_space_change_bytes: cleanup::change(free_before, free_after),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::selection;
    use crate::test_support::TempDir;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    fn file(bytes: u64, pinned: bool, downloading: bool) -> CachedFile {
        CachedFile { bytes, pinned, downloading }
    }

    struct Fixture {
        _drive: TempDir,
        cache: Arc<Mutex<Vec<CachedFile>>>,
        deleted: Arc<AtomicUsize>,
    }

    fn setup() -> (Fixture, DeliveryOptimization) {
        let drive = TempDir::new();
        let cache =
            Arc::new(Mutex::new(vec![file(1000, false, false), file(2000, false, false), file(500, true, false)]));
        let deleted = Arc::new(AtomicUsize::new(0));
        let (listed, cleared, count) = (cache.clone(), cache.clone(), deleted.clone());
        let target = DeliveryOptimization {
            available: Some(true),
            files: Some(Box::new(move || Ok(listed.lock().unwrap().clone()))),
            clear: Some(Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
                cleared.lock().unwrap().retain(|f| f.pinned);
                Ok(())
            })),
            drive: Some(drive.str()),
            ..DeliveryOptimization::default()
        };
        (Fixture { _drive: drive, cache, deleted }, target)
    }

    #[test]
    fn is_a_low_risk_target_that_all_can_choose() {
        let target = DeliveryOptimization::default();
        assert!(!target.meta().explicit_only);
        assert_eq!(target.meta().risk, Risk::Low);
        let targets: Vec<Box<dyn Target>> = vec![Box::new(target)];
        assert_eq!(selection::resolve(&targets, true, None).unwrap().len(), 1);
    }

    #[test]
    fn is_not_detected_without_the_module() {
        let target = DeliveryOptimization { available: Some(false), ..DeliveryOptimization::default() };
        assert_eq!(
            analyze_target(&target).message,
            "Not detected: The DeliveryOptimization PowerShell module was not found."
        );
    }

    #[test]
    fn counts_only_files_that_are_not_pinned_without_deleting_anything() {
        let (fixture, target) = setup();
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(3000));
        assert_eq!(result.message, "2 file(s) in the Delivery Optimization cache; 1 pinned file(s) are kept");
        assert_eq!(fixture.deleted.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn clears_the_cache_keeps_pinned_files_and_measures_the_result() {
        let (fixture, target) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success);
        assert_eq!(result.measured_bytes, Some(3000));
        assert_eq!(result.message, "Deleted 2 file(s) from the Delivery Optimization cache. Kept 1 pinned file(s).");
        assert_eq!(fixture.deleted.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn does_not_interrupt_a_download_in_progress() {
        let (fixture, target) = setup();
        fixture.cache.lock().unwrap().push(file(10, false, true));
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Skipped);
        assert!(result.message.starts_with("Windows is still downloading"), "{}", result.message);
        assert_eq!(fixture.deleted.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn does_nothing_when_only_pinned_files_are_cached() {
        let (fixture, target) = setup();
        *fixture.cache.lock().unwrap() = vec![file(500, true, false)];
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert_eq!(fixture.deleted.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reports_a_failure_when_nothing_was_removed() {
        let (_fixture, target) = setup();
        let target = DeliveryOptimization { clear: Some(Box::new(|| Err("Access is denied.".to_string()))), ..target };
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert_eq!(result.message, "2 file(s) are still in the Delivery Optimization cache: Access is denied.");
        assert_eq!(result.measured_bytes, Some(0));
    }

    #[test]
    fn reads_size_pinning_and_download_state() {
        let files = parse_files("42|1|Caching\r\n7|0|Downloading\r\n\r\n").unwrap();
        assert_eq!(files, vec![file(42, true, false), file(7, false, true)]);
        assert!(parse_files("").unwrap().is_empty());
        assert!(parse_files("WARNING: something").is_err());
    }

    #[test]
    fn never_deletes_pinned_files() {
        assert!(DELETE_SCRIPT.starts_with("Delete-DeliveryOptimizationCache -Force "));
        assert!(!DELETE_SCRIPT.contains("IncludePinnedFiles"));
    }
}
