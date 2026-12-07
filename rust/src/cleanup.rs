//! Cleanup orchestration and the measured cleanup helpers targets use.
//!
//! Cleanup runs only after analysis and confirmation (see `cli`). Each
//! target's `clean` runs in isolation: an error or panic in one target
//! produces a Failed result for that target and never stops the rest.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::deletion;
use crate::filesystem::{self, Size};
use crate::model::{CleanContext, CleanOutcome, Operation, Status, Target, TargetResult};
use crate::native::{self, RunStatus};
use crate::spinner::Spinner;
use crate::util::{eq_ignore_case, full_path};

pub fn signed(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

pub fn change(before: Option<u64>, after: Option<u64>) -> Option<i64> {
    Some(signed(after?) - signed(before?))
}

pub fn reduction(before: &Size, after: &Size) -> Option<i64> {
    (before.unreadable == 0 && after.unreadable == 0).then(|| signed(before.bytes) - signed(after.bytes))
}

/// Runs a tool's own cleanup command and measures its effect.
///
/// Measures `measure_paths` before and after the command, and the free space
/// on the drive of the first of them (or `free_space_path`). A failed command
/// that still removed something is PartialSuccess. Tools that report success
/// but leave files behind are also PartialSuccess when `expect_empty` is set.
pub struct MeasuredCommand<'a> {
    pub file_path: &'a Path,
    pub arguments: &'a [&'a str],
    pub measure_paths: Vec<PathBuf>,
    pub free_space_path: Option<String>,
    pub timeout: Duration,
    pub working_directory: Option<PathBuf>,
    pub expect_empty: bool,
    /// Runs the command instead of `native::run`; set only by tests.
    pub runner: Option<&'a native::Runner>,
}

impl<'a> MeasuredCommand<'a> {
    pub fn new(file_path: &'a Path, arguments: &'a [&'a str]) -> Self {
        MeasuredCommand {
            file_path,
            arguments,
            measure_paths: Vec::new(),
            free_space_path: None,
            timeout: Duration::from_secs(1800),
            working_directory: None,
            expect_empty: false,
            runner: None,
        }
    }

    pub fn run(&self) -> CleanOutcome {
        let free_space_at = self
            .free_space_path
            .clone()
            .or_else(|| self.measure_paths.first().map(|p| p.to_string_lossy().into_owned()));
        let can_measure = !self.measure_paths.is_empty();
        let file_name = self.file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let display =
            std::iter::once(file_name.as_str()).chain(self.arguments.iter().copied()).collect::<Vec<_>>().join(" ");
        println!("Running: {display} (press Ctrl+C to stop)");

        // Nothing may write to the console while the spinner runs.
        let spinner = Spinner::start("Measuring before cleaning");
        let before = can_measure.then(|| filesystem::measure_path_set(&self.measure_paths));
        let free_before = free_space_at.as_deref().and_then(crate::win::free_space);
        spinner.set_message(&format!("Waiting for {display}"));
        let run = match self.runner {
            Some(runner) => {
                native::note_working_directory(self.working_directory.as_deref());
                runner(self.file_path, self.arguments)
            }
            None => native::run(self.file_path, self.arguments, self.timeout, self.working_directory.as_deref()),
        };
        spinner.set_message("Measuring what was removed");
        let after = can_measure.then(|| filesystem::measure_path_set(&self.measure_paths));
        let free_after = free_space_at.as_deref().and_then(crate::win::free_space);
        drop(spinner);

        let measured = match (&before, &after) {
            (Some(b), Some(a)) => reduction(b, a),
            _ => None,
        };
        let (status, details) = if run.status == RunStatus::Success {
            let mut details = format!("Ran: {}", run.command);
            let left = after.map(|a| a.files).unwrap_or(0);
            if self.expect_empty && can_measure && left > 0 {
                details.push_str(&format!("; {left} file(s) could not be removed, possibly because they are in use"));
                (Status::PartialSuccess, details)
            } else {
                (Status::Success, details)
            }
        } else {
            let status = if measured.is_some_and(|m| m > 0) { Status::PartialSuccess } else { Status::Failed };
            (status, native::failure_message(&run))
        };
        CleanOutcome {
            status,
            details,
            measured_bytes: measured,
            free_space_change_bytes: change(free_before, free_after),
        }
    }
}

/// Combines the outcomes of several commands of one target (Poetry.ps1's
/// Join-ResikPoetryOutcome): Success when all succeeded, Failed when all
/// failed, else PartialSuccess. A total is reported only when every part was
/// measured.
pub fn join_outcomes(outcomes: &[CleanOutcome]) -> CleanOutcome {
    let status = if outcomes.iter().all(|o| o.status == Status::Success) {
        Status::Success
    } else if outcomes.iter().all(|o| o.status == Status::Failed) {
        Status::Failed
    } else {
        Status::PartialSuccess
    };
    let sum = |part: fn(&CleanOutcome) -> Option<i64>| outcomes.iter().map(part).sum::<Option<i64>>();
    CleanOutcome {
        status,
        details: outcomes.iter().map(|o| o.details.as_str()).collect::<Vec<_>>().join("; "),
        measured_bytes: sum(|o| o.measured_bytes),
        free_space_change_bytes: sum(|o| o.free_space_change_bytes),
    }
}

fn deletion_outcome(
    label: &str,
    before: Size,
    after: Size,
    errors: &[String],
    free: Option<i64>,
    in_use_hint: &str,
) -> CleanOutcome {
    let measured = reduction(&before, &after);
    if errors.is_empty() {
        return CleanOutcome {
            status: Status::Success,
            details: format!("Deleted {} file(s) in {label}", before.files),
            measured_bytes: measured,
            free_space_change_bytes: free,
        };
    }
    let removed_files = before.files.saturating_sub(after.files);
    let status =
        if removed_files > 0 || measured.is_some_and(|m| m > 0) { Status::PartialSuccess } else { Status::Failed };
    let mut details = format!(
        "Deleted {removed_files} file(s) in {label}; {} item(s) could not be deleted, for example {}",
        errors.len(),
        errors[0]
    );
    if !in_use_hint.is_empty() {
        details.push_str(&format!(". {in_use_hint}"));
    }
    CleanOutcome { status, details, measured_bytes: measured, free_space_change_bytes: free }
}

/// Deletes the items in a folder whose names match `filter` and measures the
/// effect, for targets with no cleanup command of their own. Items in use are
/// skipped: the result is PartialSuccess when something was removed, else
/// Failed.
pub fn measured_deletion(path: &str, filter: &str, in_use_hint: &str) -> Result<CleanOutcome, String> {
    let protected = filesystem::protected_paths();
    if let Some(issue) = filesystem::path_safety_issue(path, &protected) {
        return Err(format!("Refusing to clean: {issue}"));
    }
    println!("Deleting: {}", Path::new(path).join(filter).display());
    let folder = Path::new(path);
    let spinner = Spinner::start("Measuring before cleaning");
    let before = filesystem::measure_directory_content(folder, filter);
    let free_before = crate::win::free_space(path);
    spinner.set_message(&format!("Deleting files in {path}"));
    let errors = deletion::remove_directory_content(path, filter, &protected)?;
    spinner.set_message("Measuring what was removed");
    let after = filesystem::measure_directory_content(folder, filter);
    let free_after = crate::win::free_space(path);
    drop(spinner);
    Ok(deletion_outcome(path, before, after, &errors, change(free_before, free_after), in_use_hint))
}

/// Empties several folders (each folder is kept unless `remove_folder`) and
/// measures the effect as a whole. Every folder must pass the safety check
/// before anything is deleted. `label` names the cache, such as "the Edge
/// cache".
pub fn measured_folder_set_deletion(
    paths: &[String],
    label: &str,
    in_use_hint: &str,
    remove_folder: bool,
) -> Result<CleanOutcome, String> {
    let protected = filesystem::protected_paths();
    for folder in paths {
        if let Some(issue) = filesystem::path_safety_issue(folder, &protected) {
            return Err(format!("Refusing to clean {label}: {issue}"));
        }
    }
    let Some(first) = paths.first() else {
        return Err(format!("Refusing to clean {label}: no folders were given."));
    };
    println!("Deleting the contents of {} folder(s) in {label}", paths.len());

    let path_bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let spinner = Spinner::start("Measuring before cleaning");
    let before = filesystem::measure_path_set(&path_bufs);
    let free_before = crate::win::free_space(first);
    let mut errors: Vec<String> = Vec::new();
    for folder in paths {
        spinner.set_message(&format!("Deleting files in {folder}"));
        match deletion::remove_directory_content(folder, "*", &protected) {
            Ok(folder_errors) => {
                let empty = std::fs::read_dir(folder).map(|mut e| e.next().is_none()).unwrap_or(false);
                if remove_folder && folder_errors.is_empty() && empty {
                    // Not recursive: an empty folder, or a link, is all it removes.
                    if let Err(error) = std::fs::remove_dir(folder) {
                        errors.push(format!("{folder}: {}", crate::util::io_reason(&error)));
                    }
                }
                errors.extend(folder_errors);
            }
            Err(error) => errors.push(error),
        }
    }
    spinner.set_message("Measuring what was removed");
    let after = filesystem::measure_path_set(&path_bufs);
    let free_after = crate::win::free_space(first);
    drop(spinner);
    Ok(deletion_outcome(label, before, after, &errors, change(free_before, free_after), in_use_hint))
}

/// Where `measured_aged_deletion` looks: files matching `include` in `path`
/// (and its subfolders with `recurse`) last written and created before
/// `before`.
#[derive(Clone, Debug)]
pub struct AgedFileLocation {
    pub path: String,
    pub before: SystemTime,
    pub include: Vec<String>,
    pub recurse: bool,
    /// Also remove subfolders that are empty afterwards and were created
    /// before `before`.
    pub prune_folders: bool,
    /// `path` is itself a protected location (TEMP) that may still be
    /// searched: only files and empty subfolders in it are deleted.
    pub allow_protected_root: bool,
}

impl AgedFileLocation {
    /// The protected paths that apply: `all`, minus the location itself when
    /// it allows a protected root.
    fn protection(&self, all: &[String]) -> Vec<String> {
        let full = full_path(&self.path).unwrap_or_default();
        all.iter().filter(|p| !(self.allow_protected_root && eq_ignore_case(p, &full))).cloned().collect()
    }
}

/// Sums the old files over several locations.
pub fn measure_aged_locations(locations: &[AgedFileLocation]) -> Size {
    let mut size = Size::default();
    for place in locations {
        let found = deletion::find_aged_files(Path::new(&place.path), place.before, &place.include, place.recurse);
        size.bytes += found.bytes;
        size.files += found.files.len() as u64;
        size.unreadable += found.unreadable;
    }
    size
}

/// Deletes old files in several locations and measures the effect. Files are
/// found again here rather than taken from the analysis. Files in use are
/// skipped: the result is PartialSuccess when something was removed, else
/// Failed. The measured size is that of the files actually deleted.
pub fn measured_aged_deletion(
    locations: &[AgedFileLocation],
    label: &str,
    in_use_hint: &str,
) -> Result<CleanOutcome, String> {
    measured_aged_deletion_with(locations, label, in_use_hint, &filesystem::protected_paths())
}

/// `measured_aged_deletion` with the protected paths given, so tests can
/// protect their own folders.
pub fn measured_aged_deletion_with(
    locations: &[AgedFileLocation],
    label: &str,
    in_use_hint: &str,
    protected: &[String],
) -> Result<CleanOutcome, String> {
    for place in locations {
        if let Some(issue) = filesystem::path_safety_issue(&place.path, &place.protection(protected)) {
            return Err(format!("Refusing to clean {label}: {issue}"));
        }
    }
    let Some(first) = locations.first() else {
        return Err(format!("Refusing to clean {label}: no locations were given."));
    };
    let paths: Vec<&str> = locations.iter().map(|l| l.path.as_str()).collect();
    println!("Deleting old files in {}", paths.join(", "));

    let mut errors: Vec<String> = Vec::new();
    let (mut removed_bytes, mut removed_files, mut removed_folders) = (0u64, 0u64, 0u64);
    let spinner = Spinner::start(&format!("Finding old files in {label}"));
    let free_before = crate::win::free_space(&first.path);
    for place in locations {
        spinner.set_message(&format!("Deleting old files in {}", place.path));
        let protection = place.protection(protected);
        let found = deletion::find_aged_files(Path::new(&place.path), place.before, &place.include, place.recurse);
        match deletion::remove_aged_files(&found.files, &place.path, &protection) {
            Ok(removal) => {
                removed_bytes += removal.removed_bytes;
                removed_files += removal.removed_files;
                errors.extend(removal.errors);
            }
            Err(error) => {
                errors.push(error);
                continue;
            }
        }
        if place.prune_folders {
            match deletion::remove_empty_folders(&place.path, place.before, &protection) {
                Ok(count) => removed_folders += count,
                Err(error) => errors.push(error),
            }
        }
    }
    let free_after = crate::win::free_space(&first.path);
    drop(spinner);

    let mut details = format!("Deleted {removed_files} file(s) in {label}");
    if removed_folders > 0 {
        details.push_str(&format!(" and {removed_folders} empty folder(s)"));
    }
    let status = if errors.is_empty() {
        Status::Success
    } else {
        details.push_str(&format!("; {} file(s) could not be deleted, for example {}", errors.len(), errors[0]));
        if !in_use_hint.is_empty() {
            details.push_str(&format!(". {in_use_hint}"));
        }
        if removed_files > 0 { Status::PartialSuccess } else { Status::Failed }
    };
    Ok(CleanOutcome {
        status,
        details,
        measured_bytes: Some(signed(removed_bytes)),
        free_space_change_bytes: change(free_before, free_after),
    })
}

/// Runs one target's `clean` in isolation and turns its outcome into a
/// result. `estimated_bytes` is carried over from the analysis.
pub fn clean_target(target: &dyn Target, estimated_bytes: Option<u64>, context: CleanContext) -> TargetResult {
    let id = &target.meta().id;
    if !target.can_clean() {
        let mut result =
            TargetResult::new(id, Operation::Clean, Status::Unsupported, "This target supports analysis only.");
        result.estimated_bytes = estimated_bytes;
        return result;
    }
    let started = Instant::now();
    let context = CleanContext { can_prompt: context.can_prompt, accept_all: context.can_prompt && context.accept_all };
    let outcome = catch_unwind(AssertUnwindSafe(|| target.clean(&context)));
    let mut result = match outcome {
        Ok(Ok(outcome))
            if matches!(
                outcome.status,
                Status::Success | Status::PartialSuccess | Status::Failed | Status::Skipped
            ) =>
        {
            let mut result = TargetResult::new(id, Operation::Clean, outcome.status, &outcome.details);
            result.measured_bytes = outcome.measured_bytes;
            result.free_space_change_bytes = outcome.free_space_change_bytes;
            result
        }
        Ok(Ok(outcome)) => TargetResult::new(
            id,
            Operation::Clean,
            Status::Failed,
            &format!("Cleanup failed: Cleanup returned an invalid status '{}'.", outcome.status),
        ),
        Ok(Err(error)) => TargetResult::new(id, Operation::Clean, Status::Failed, &format!("Cleanup failed: {error}")),
        Err(_) => TargetResult::new(id, Operation::Clean, Status::Failed, "Cleanup failed: unexpected error"),
    };
    result.estimated_bytes = estimated_bytes;
    result.duration = Some(started.elapsed());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::testing::FakeTarget;
    use crate::test_support::TempDir;

    fn cmd_exe() -> PathBuf {
        Path::new(&crate::win::system_folder()).join("cmd.exe")
    }

    #[test]
    fn measured_command_success_and_failure() {
        let temp = TempDir::new();
        temp.file(r"cache\a.bin", 100);
        let cache = temp.path().join("cache");
        // Separate arguments: cmd.exe /c does not understand the \" escapes
        // a single quoted argument would need.
        let file = cache.join("a.bin").to_string_lossy().into_owned();
        assert!(!file.contains(' '), "the test needs a TEMP path without spaces");
        let cmd = cmd_exe();
        let args = ["/d", "/c", "del", "/q", file.as_str()];
        let mut command = MeasuredCommand::new(&cmd, &args);
        command.measure_paths = vec![cache.clone()];
        let outcome = command.run();
        assert_eq!(outcome.status, Status::Success, "{}", outcome.details);
        assert_eq!(outcome.measured_bytes, Some(100));
        assert!(outcome.free_space_change_bytes.is_some());
        assert!(outcome.details.starts_with("Ran: cmd.exe /d /c del /q"));

        let fail_args = ["/d", "/c", "exit 2"];
        let mut failing = MeasuredCommand::new(&cmd, &fail_args);
        failing.measure_paths = vec![cache];
        let outcome = failing.run();
        assert_eq!(outcome.status, Status::Failed);
        assert_eq!(outcome.measured_bytes, Some(0));
        assert_eq!(outcome.details, "cmd.exe /d /c exit 2 exited with code 2.");
    }

    #[test]
    fn spinner_shows_the_command_and_stops_before_reporting() {
        let tool = Path::new(r"C:\fake\tool.exe");
        let args = ["cache", "clean"];
        let runner = |file: &Path, args: &[&str]| native::NativeRun::fake(file, args, RunStatus::Success, "");
        let mut command = MeasuredCommand::new(tool, &args);
        command.runner = Some(&runner);
        let (outcome, log) = crate::spinner::testing::record(|| command.run());
        assert_eq!(outcome.status, Status::Success);
        assert_eq!(
            log,
            vec![
                "start: Measuring before cleaning",
                "Waiting for tool.exe cache clean",
                "Measuring what was removed",
                "stop"
            ]
        );
    }

    #[test]
    fn spinner_names_each_folder_being_emptied() {
        let temp = TempDir::new();
        temp.file("a.bin", 1);
        let folders = vec![temp.str()];
        let ((), log) = crate::spinner::testing::record(|| {
            measured_folder_set_deletion(&folders, "the test cache", "", false).unwrap();
        });
        assert_eq!(
            log,
            vec![
                "start: Measuring before cleaning".to_string(),
                format!("Deleting files in {}", temp.str()),
                "Measuring what was removed".to_string(),
                "stop".to_string()
            ]
        );
    }

    #[test]
    fn measured_command_expecting_empty_reports_leftovers() {
        let temp = TempDir::new();
        temp.file(r"cache\a.bin", 10);
        let cmd = cmd_exe();
        let args = ["/d", "/c", "exit 0"];
        let mut command = MeasuredCommand::new(&cmd, &args);
        command.measure_paths = vec![temp.path().join("cache")];
        command.expect_empty = true;
        let outcome = command.run();
        assert_eq!(outcome.status, Status::PartialSuccess);
        assert!(outcome.details.ends_with("; 1 file(s) could not be removed, possibly because they are in use"));
    }

    #[test]
    fn measured_command_without_paths_measures_nothing() {
        let args = ["/d", "/c", "exit 0"];
        let cmd = cmd_exe();
        let outcome = MeasuredCommand::new(&cmd, &args).run();
        assert_eq!(outcome.status, Status::Success);
        assert_eq!(outcome.measured_bytes, None);
        assert_eq!(outcome.free_space_change_bytes, None);
    }

    #[test]
    fn measured_deletion_empties_matching_items() {
        let temp = TempDir::new();
        temp.file("thumbcache_1.db", 30);
        let kept = temp.file("other.db", 5);
        let outcome = measured_deletion(&temp.str(), "thumbcache_*", "").unwrap();
        assert_eq!(outcome.status, Status::Success);
        assert_eq!(outcome.measured_bytes, Some(30));
        assert_eq!(outcome.details, format!("Deleted 1 file(s) in {}", temp.str()));
        assert!(kept.exists());
    }

    #[test]
    fn measured_deletion_reports_files_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = TempDir::new();
        let locked = temp.file("locked.bin", 10);
        temp.file("free.bin", 10);
        let handle = std::fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();
        let outcome = measured_deletion(&temp.str(), "*", "Close the app first.").unwrap();
        drop(handle);
        assert_eq!(outcome.status, Status::PartialSuccess);
        assert_eq!(outcome.measured_bytes, Some(10));
        assert!(
            outcome
                .details
                .starts_with(&format!("Deleted 1 file(s) in {}; 1 item(s) could not be deleted", temp.str()))
        );
        assert!(outcome.details.ends_with(". Close the app first."));
    }

    #[test]
    fn measured_deletion_refuses_unsafe_paths() {
        assert!(measured_deletion(r"C:\", "*", "").unwrap_err().starts_with("Refusing to clean:"));
    }

    #[test]
    fn folder_set_deletion() {
        let temp = TempDir::new();
        temp.file(r"a\x.bin", 10);
        temp.file(r"b\y.bin", 20);
        let folders = vec![
            temp.path().join("a").to_string_lossy().into_owned(),
            temp.path().join("b").to_string_lossy().into_owned(),
        ];
        let outcome = measured_folder_set_deletion(&folders, "the test cache", "", false).unwrap();
        assert_eq!(outcome.status, Status::Success);
        assert_eq!(outcome.measured_bytes, Some(30));
        assert_eq!(outcome.details, "Deleted 2 file(s) in the test cache");
        assert!(temp.path().join("a").exists());

        temp.file(r"a\z.bin", 1);
        measured_folder_set_deletion(&folders, "the test cache", "", true).unwrap();
        assert!(!temp.path().join("a").exists() && !temp.path().join("b").exists());
    }

    #[test]
    fn aged_deletion() {
        let temp = TempDir::new();
        temp.file("old.log", 10);
        temp.file(r"sub\deep.log", 10);
        temp.dir(r"empty\inner");
        let location = AgedFileLocation {
            path: temp.str(),
            before: SystemTime::now() + Duration::from_secs(60),
            include: vec!["*.log".to_string()],
            recurse: true,
            prune_folders: true,
            allow_protected_root: false,
        };
        assert_eq!(measure_aged_locations(std::slice::from_ref(&location)).bytes, 20);
        let outcome = measured_aged_deletion(&[location], "the test folder", "").unwrap();
        assert_eq!(outcome.status, Status::Success);
        assert_eq!(outcome.measured_bytes, Some(20));
        assert_eq!(outcome.details, "Deleted 2 file(s) in the test folder and 3 empty folder(s)");
    }

    #[test]
    fn aged_deletion_may_search_temp_only_when_allowed() {
        let temp_root = full_path(&std::env::var("TEMP").unwrap()).unwrap();
        let mut location = AgedFileLocation {
            path: temp_root,
            before: SystemTime::UNIX_EPOCH,
            include: vec!["*".to_string()],
            recurse: false,
            prune_folders: false,
            allow_protected_root: false,
        };
        let error = measured_aged_deletion(std::slice::from_ref(&location), "TEMP", "").unwrap_err();
        assert!(error.contains("protected location"), "{error}");
        // With a cutoff in 1970 nothing is old enough to be deleted.
        location.allow_protected_root = true;
        let outcome = measured_aged_deletion(&[location], "TEMP", "").unwrap();
        assert_eq!(outcome.measured_bytes, Some(0));
    }

    #[test]
    fn clean_target_isolates_failures() {
        let ok = FakeTarget::new("ok", Some(5));
        let result = clean_target(&ok, Some(5), CleanContext { can_prompt: false, accept_all: true });
        assert_eq!(result.status, Status::Success);
        assert_eq!(result.estimated_bytes, Some(5));
        assert_eq!(result.measured_bytes, Some(10));
        assert_eq!(result.free_space_change_bytes, Some(12));
        // accept_all is never passed on without someone to prompt.
        assert!(!ok.last_context.lock().unwrap().unwrap().accept_all);

        let failing = FakeTarget::new("bad", None).with_clean(|_| Err("Refusing to clean: x".to_string()));
        assert_eq!(
            clean_target(&failing, None, CleanContext::default()).message,
            "Cleanup failed: Refusing to clean: x"
        );

        let panicking = FakeTarget::new("panic", None).with_clean(|_| panic!("boom"));
        assert_eq!(clean_target(&panicking, None, CleanContext::default()).status, Status::Failed);

        let invalid = FakeTarget::new("invalid", None).with_clean(|_| {
            Ok(CleanOutcome {
                status: Status::AnalysisOnly,
                details: String::new(),
                measured_bytes: None,
                free_space_change_bytes: None,
            })
        });
        assert_eq!(
            clean_target(&invalid, None, CleanContext::default()).message,
            "Cleanup failed: Cleanup returned an invalid status 'AnalysisOnly'."
        );

        let report_only = FakeTarget::new("gradle", None).analysis_only();
        let result = clean_target(&report_only, None, CleanContext::default());
        assert_eq!(result.status, Status::Unsupported);
        assert_eq!(report_only.calls(), 0);
    }
}
