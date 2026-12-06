//! pip cache target (pip), from DeveloperCleanup/Pip.ps1
//! (https://pip.pypa.io/en/stable/cli/pip_cache/).
//!
//! Uses pip's own commands, verified against pip 26:
//!   python -m pip cache dir                          read-only
//!   python -m pip cache purge --cache-dir <dir>      removes cached files
//! "pip cache purge" deletes only the files in the http, http-v2, and wheels
//! subfolders of the cache, so those are what Resik measures.
//!
//! The pip cache is shared by all Python installations of the user (unless
//! one is configured differently), so one interpreter is enough. Resik uses,
//! in order: python.exe on PATH, the py launcher, then a uv-managed Python
//! found with "uv python find --managed-python --no-project". The python.exe
//! that Windows places in WindowsApps when no Python is installed opens the
//! Microsoft Store, so it is never run.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};
use crate::util::eq_ignore_case;

const NOT_FOUND: &str = "No Python with pip was found.";
const MINUTE: Duration = Duration::from_secs(60);

/// %LOCALAPPDATA%\Microsoft\WindowsApps.
pub fn windows_apps_folder() -> String {
    super::join(&filesystem::local_app_data(), r"Microsoft\WindowsApps")
}

/// True for the WindowsApps python.exe alias (in `windows_apps`) when no
/// Store Python is installed.
pub fn is_windows_apps_python_stub(path: &Path, windows_apps: &str) -> bool {
    let directory = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if !eq_ignore_case(directory.trim_end_matches('\\'), windows_apps.trim_end_matches('\\')) {
        return false;
    }
    let store_python = std::fs::read_dir(windows_apps).map(|entries| {
        entries.flatten().any(|e| {
            e.path().is_dir()
                && crate::util::wildcard_match("PythonSoftwareFoundation.Python.*", &e.file_name().to_string_lossy())
        })
    });
    !store_python.unwrap_or(false)
}

/// An interpreter to try.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Python {
    pub path: PathBuf,
    pub source: &'static str,
}

pub struct Pip {
    meta: TargetMeta,
    pub(super) tools: Tools,
    /// The WindowsApps folder, unless a test points it elsewhere.
    pub(super) windows_apps: Option<String>,
}

impl Default for Pip {
    fn default() -> Self {
        Pip {
            meta: TargetMeta::new(
                "pip",
                "pip cache",
                Category::Developer,
                Risk::Low,
                "Removes downloaded and locally built packages from the pip cache by running \"python -m pip cache \
                 purge\". Installed packages and virtual environments are not touched; pip downloads or builds \
                 packages again when it next needs them.",
            ),
            tools: Tools::default(),
            windows_apps: None,
        }
    }
}

/// The subfolders whose files "pip cache purge" deletes.
fn cache_paths(cache_dir: &str) -> Vec<PathBuf> {
    ["http", "http-v2", "wheels"].iter().map(|name| Path::new(cache_dir).join(name)).collect()
}

impl Pip {
    /// The interpreters to try, in order.
    pub fn candidates(&self) -> Vec<Python> {
        let windows_apps = self.windows_apps.clone().unwrap_or_else(windows_apps_folder);
        let mut found: Vec<Python> = self
            .tools
            .resolve_all("python", ".exe")
            .into_iter()
            .filter(|path| !is_windows_apps_python_stub(path, &windows_apps))
            .map(|path| Python { path, source: "python on PATH" })
            .collect();
        if let Some(py) = self.tools.resolve("py", ".exe") {
            found.push(Python { path: py, source: "py launcher" });
        }
        if let Some(uv) = self.tools.resolve("uv", ".exe") {
            // A uv-managed interpreter (these include pip), never a project's
            // virtual environment, and never a download.
            let run = self.tools.run(
                &uv,
                &["python", "find", "--managed-python", "--no-project", "--no-python-downloads"],
                MINUTE,
            );
            if let Ok(line) = native::single_line(&run)
                && Path::new(&line).is_file()
            {
                found.push(Python { path: PathBuf::from(line), source: "uv-managed Python" });
            }
        }
        found
    }

    /// True when "python -m pip --version" succeeds with this interpreter.
    fn pip_works(&self, python: &Path) -> bool {
        self.tools.run(python, &["-m", "pip", "--version", "--disable-pip-version-check"], MINUTE).status
            == RunStatus::Success
    }

    /// The first candidate whose pip works.
    pub fn find_python(&self) -> Option<Python> {
        self.candidates().into_iter().find(|candidate| self.pip_works(&candidate.path))
    }

    /// The interpreter `find_python` would choose and its validated cache
    /// folder. "pip cache dir" runs first: when it works, pip works, so the
    /// "pip --version" check is needed only when it fails. Each Python start
    /// takes a few hundred milliseconds.
    pub fn find_cache(&self) -> Result<Option<(Python, String)>, String> {
        for candidate in self.candidates() {
            let run = self.tools.run(
                &candidate.path,
                &["-m", "pip", "cache", "dir", "--no-input", "--disable-pip-version-check"],
                MINUTE,
            );
            if run.status != RunStatus::Success && !self.pip_works(&candidate.path) {
                continue;
            }
            let cache_dir = native::single_line(&run)?;
            if let Some(issue) = filesystem::safety_issue(&cache_dir) {
                return Err(format!("Refusing to clean the pip cache: {issue}"));
            }
            return Ok(Some((candidate, cache_dir)));
        }
        Ok(None)
    }
}

impl Target for Pip {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.find_python() {
            Some(python) => {
                Detection { available: true, details: format!("{} ({})", python.path.display(), python.source) }
            }
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (python, cache_dir) = self.find_cache()?.ok_or(NOT_FOUND)?;
        let size = filesystem::measure_path_set(&cache_paths(&cache_dir));
        let mut details = format!("{cache_dir} ({} files, using {})", size.files, python.source);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (python, cache_dir) = self.find_cache()?.ok_or(NOT_FOUND)?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {cache_dir}; nothing to clean.")));
        }
        let arguments = [
            "-m",
            "pip",
            "cache",
            "purge",
            "--cache-dir",
            cache_dir.as_str(),
            "--no-input",
            "--disable-pip-version-check",
        ];
        let mut command = MeasuredCommand::new(&python.path, &arguments);
        command.measure_paths = cache_paths(&cache_dir);
        command.free_space_path = Some(cache_dir.clone());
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
    use crate::native::NativeRun;
    use crate::native::testing::{calls_with, fake_tools};
    use crate::test_support::TempDir;

    fn ok(file: &Path, arguments: &[&str]) -> NativeRun {
        NativeRun::fake(file, arguments, RunStatus::Success, "")
    }

    #[test]
    fn treats_windows_apps_python_as_a_stub_only_without_a_store_python() {
        let temp = TempDir::new();
        let windows_apps = temp.str();
        let python = temp.path().join("python.exe");
        assert!(is_windows_apps_python_stub(&python, &windows_apps));
        temp.dir("PythonSoftwareFoundation.Python.3.13_x");
        assert!(!is_windows_apps_python_stub(&python, &windows_apps));
        assert!(!is_windows_apps_python_stub(Path::new(r"C:\Python313\python.exe"), &windows_apps));
    }

    #[test]
    fn skips_the_store_stub_and_interpreters_without_pip() {
        let temp = TempDir::new();
        let stub = temp.path().join("python.exe").to_string_lossy().into_owned();
        let (tools, calls) =
            fake_tools(&[("python", &[&stub, r"C:\NoPip\python.exe", r"C:\Good\python.exe"])], |file, arguments| {
                assert!(!file.to_string_lossy().contains("resik-test"), "the stub must never run");
                let status = if file.starts_with(r"C:\Good") { RunStatus::Success } else { RunStatus::NonZeroExit };
                NativeRun::fake(file, arguments, status, "")
            });
        let pip = Pip { tools, windows_apps: Some(temp.str()), ..Pip::default() };
        assert_eq!(pip.find_python().unwrap().path, PathBuf::from(r"C:\Good\python.exe"));
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn falls_back_to_a_uv_managed_python_never_a_project_environment() {
        let temp = TempDir::new();
        let uv_python = temp.file(r"uvpython\python.exe", 1).to_string_lossy().into_owned();
        let reported = uv_python.clone();
        let (tools, calls) = fake_tools(&[("uv", &[r"C:\fake\uv.exe"])], move |file, arguments| {
            if file.ends_with("uv.exe") { ok(file, arguments).with_stdout(&reported) } else { ok(file, arguments) }
        });
        let pip = Pip { tools, windows_apps: Some(temp.str()), ..Pip::default() };
        let found = pip.find_python().unwrap();
        assert_eq!(found, Python { path: PathBuf::from(&uv_python), source: "uv-managed Python" });
        let find = calls_with(&calls, "--managed-python");
        assert_eq!(find.len(), 1);
        assert!(
            find[0].contains(&"--no-project".to_string()) && find[0].contains(&"--no-python-downloads".to_string())
        );
    }

    #[test]
    fn finds_nothing_when_nothing_has_pip() {
        let (tools, _calls) = fake_tools(&[], ok);
        let pip = Pip { tools, windows_apps: Some(String::new()), ..Pip::default() };
        assert!(pip.find_python().is_none());
        assert!(pip.find_cache().unwrap().is_none());
    }

    fn two_pythons(cache_dir: &str, cache_dir_fails: bool) -> (Pip, crate::native::testing::Calls) {
        let cache_dir = cache_dir.to_string();
        let (tools, calls) = fake_tools(
            &[("python", &[r"C:\NoPip\python.exe"]), ("py", &[r"C:\Good\python.exe"])],
            move |file, arguments| {
                if file.starts_with(r"C:\NoPip") {
                    return NativeRun::failed(
                        file,
                        arguments,
                        RunStatus::NonZeroExit,
                        "python.exe exited with code 1.",
                        "",
                    );
                }
                if arguments.contains(&"cache") && cache_dir_fails {
                    return NativeRun::failed(
                        file,
                        arguments,
                        RunStatus::NonZeroExit,
                        "python.exe exited with code 1.",
                        "ERROR: cache is disabled",
                    );
                }
                if arguments.contains(&"cache") {
                    ok(file, arguments).with_stdout(&format!("{cache_dir}\r\n"))
                } else {
                    ok(file, arguments)
                }
            },
        );
        (Pip { tools, windows_apps: Some(String::new()), ..Pip::default() }, calls)
    }

    #[test]
    fn skips_an_interpreter_without_pip_and_starts_python_only_once_for_one_that_works() {
        let temp = TempDir::new();
        let cache = temp.path().join("pip-cache").to_string_lossy().into_owned();
        let (pip, calls) = two_pythons(&cache, false);
        let (python, cache_dir) = pip.find_cache().unwrap().unwrap();
        assert_eq!(python.path, PathBuf::from(r"C:\Good\python.exe"));
        assert_eq!(cache_dir, cache);
        let good = calls.lock().unwrap().iter().filter(|c| c[0] == r"C:\Good\python.exe").count();
        assert_eq!(good, 1);
    }

    #[test]
    fn reports_a_failing_pip_cache_dir_when_that_interpreter_has_pip() {
        let (pip, _calls) = two_pythons(r"C:\x", true);
        assert_eq!(pip.find_cache().unwrap_err(), "python.exe exited with code 1. ERROR: cache is disabled");
    }

    fn pip_target(reported: &str, cache: &str) -> (Pip, crate::native::testing::Calls) {
        let (reported, cache) = (reported.to_string(), cache.to_string());
        let (tools, calls) = fake_tools(&[("python", &[r"C:\fake\python.exe"])], move |file, arguments| {
            if arguments.contains(&"dir") {
                return ok(file, arguments).with_stdout(&format!("{reported}\r\n"));
            }
            if arguments.contains(&"purge") {
                for name in ["http", "http-v2", "wheels"] {
                    let folder = Path::new(&cache).join(name);
                    if folder.is_dir() {
                        std::fs::remove_dir_all(&folder).unwrap();
                        std::fs::create_dir(&folder).unwrap();
                    }
                }
            }
            ok(file, arguments)
        });
        (Pip { tools, windows_apps: Some(String::new()), ..Pip::default() }, calls)
    }

    fn pip_cache() -> (TempDir, String) {
        let temp = TempDir::new();
        temp.file(r"pip\http-v2\a\b", 2000);
        temp.file(r"pip\wheels\x\pkg.whl", 500);
        temp.file(r"pip\selfcheck\other.json", 70);
        let cache = temp.path().join("pip").to_string_lossy().into_owned();
        (temp, cache)
    }

    #[test]
    fn is_not_detected_without_a_python_that_has_pip() {
        let (tools, _calls) = fake_tools(&[], ok);
        let pip = Pip { tools, windows_apps: Some(String::new()), ..Pip::default() };
        assert_eq!(analyze_target(&pip).status, Status::Skipped);
    }

    #[test]
    fn measures_only_the_folders_that_pip_cache_purge_empties() {
        let (_temp, cache) = pip_cache();
        let (pip, calls) = pip_target(&cache, &cache);
        let result = analyze_target(&pip);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(2500));
        assert!(calls_with(&calls, "purge").is_empty());
    }

    #[test]
    fn runs_pip_cache_purge_on_the_validated_directory() {
        let (_temp, cache) = pip_cache();
        let (pip, calls) = pip_target(&cache, &cache);
        let result = clean_target(&pip, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(
            calls_with(&calls, "purge"),
            [vec![
                r"C:\fake\python.exe",
                "-m",
                "pip",
                "cache",
                "purge",
                "--cache-dir",
                cache.as_str(),
                "--no-input",
                "--disable-pip-version-check"
            ]]
        );
        assert_eq!(result.measured_bytes, Some(2500));
    }

    #[test]
    fn refuses_a_protected_cache_location() {
        let (_temp, cache) = pip_cache();
        let (pip, calls) = pip_target(&filesystem::local_app_data(), &cache);
        let result = clean_target(&pip, None, CleanContext::default());
        assert!(result.message.contains("Refusing to clean the pip cache"), "{}", result.message);
        assert!(calls_with(&calls, "purge").is_empty());
    }
}
