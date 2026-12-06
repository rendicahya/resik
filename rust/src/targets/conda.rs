//! Conda package cache target (conda), from DeveloperCleanup/Conda.ps1
//! (https://docs.conda.io/projects/conda/en/latest/commands/clean.html).
//!
//!   conda clean --all --dry-run --json   read-only; lists what would be removed
//!   conda clean --all --yes --json       removes it
//! --all removes the index cache, unused packages and tarballs in writable
//! package caches, temporary files, and log files. --force-pkgs-dirs is never
//! used. Conda treats a package as unused when no file in it has more than one
//! hard link and no known environment links to it with a symbolic link.
//! Environments that "conda info --envs" does not list are not checked for
//! symbolic links into the package cache, which is why the risk is Medium.
//!
//! In the --json preview, "tarballs" and "packages" each have "total_size"
//! (bytes) and "pkgs_dirs" (an object whose names are the package cache
//! directories that have something to remove), and "index_cache" has "files".
//! Verified against conda's documentation and its source (conda/cli/
//! main_clean.py) only: conda was not installed on the development machine.
//!
//! conda is found as conda.exe on PATH, or through CONDA_EXE, which conda's
//! shell integration sets (condabin\conda.bat is not used).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::json;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};
use crate::util::{eq_ignore_case, full_path, starts_with_ignore_case};

/// conda.exe named by CONDA_EXE (`variable`), when it is a rooted path to an
/// existing file called conda.exe.
pub fn conda_from_variable(variable: Option<&str>) -> Option<PathBuf> {
    let value = variable.filter(|v| !v.is_empty())?;
    let path = Path::new(value);
    let named_conda = path.file_name().is_some_and(|name| eq_ignore_case(&name.to_string_lossy(), "conda.exe"));
    if path.has_root() && named_conda && path.is_file() { full_path(value).map(PathBuf::from) } else { None }
}

/// What "conda clean --all --dry-run --json" reports: the unused packages
/// and tarballs, and the validated folders the cleanup affects, without
/// nested duplicates.
#[derive(Debug, PartialEq)]
pub struct Preview {
    pub estimated_bytes: u64,
    pub paths: Vec<String>,
}

/// Reads a preview from conda's output (`command` names the command for
/// messages).
pub fn read_preview(stdout: &str, command: &str) -> Result<Preview, String> {
    let preview = json::first_object(stdout).map_err(|error| format!("Unexpected output from '{command}': {error}"))?;
    let mut bytes = 0u64;
    let mut paths: Vec<String> = Vec::new();
    for name in ["tarballs", "packages"] {
        let section =
            preview.get(name).ok_or_else(|| format!("Unexpected output from '{command}': '{name}' is missing."))?;
        bytes += section.get("total_size").and_then(json::Value::as_u64).unwrap_or(0);
        paths.extend(section.get("pkgs_dirs").map(json::Value::member_names).unwrap_or_default());
    }
    if let Some(files) = preview.get("index_cache").and_then(|i| i.get("files")) {
        paths.extend(files.member_names());
    }
    let mut checked: Vec<String> = Vec::new();
    for path in paths {
        if checked.contains(&path) {
            continue;
        }
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Refusing to clean the conda package cache: {issue}"));
        }
        checked.push(path);
    }
    let checked: Vec<String> = checked.iter().map(|p| full_path(p).unwrap_or_else(|| p.clone())).collect();
    // Measure a folder once, even when conda lists it and a folder inside it.
    let outer = checked
        .iter()
        .filter(|path| !checked.iter().any(|other| starts_with_ignore_case(path, &format!("{other}\\"))))
        .cloned()
        .collect();
    Ok(Preview { estimated_bytes: bytes, paths: outer })
}

pub struct Conda {
    meta: TargetMeta,
    pub(super) tools: Tools,
    /// The value of CONDA_EXE, unless a test sets it (`Some(None)`: unset).
    pub(super) conda_exe_variable: Option<Option<String>>,
}

impl Default for Conda {
    fn default() -> Self {
        Conda {
            meta: TargetMeta::new(
                "conda",
                "Conda package cache",
                Category::Developer,
                Risk::Medium,
                "Removes unused packages, downloaded package files, the index cache, and logs by running \"conda \
                 clean --all\". Environments and their installed packages are kept. Conda checks only the \
                 environments it knows about (conda info --envs) for links into the package cache, so an \
                 environment it does not list could lose files. Conda downloads packages again when needed.",
            ),
            tools: Tools::default(),
            conda_exe_variable: None,
        }
    }
}

impl Conda {
    fn conda(&self) -> Option<PathBuf> {
        if let Some(conda) = self.tools.resolve("conda", ".exe") {
            return Some(conda);
        }
        let variable = self.conda_exe_variable.clone().unwrap_or_else(|| std::env::var("CONDA_EXE").ok());
        conda_from_variable(variable.as_deref())
    }

    fn preview(&self) -> Result<(PathBuf, Preview), String> {
        let conda = self.conda().ok_or("conda.exe was not found.")?;
        let run = self.tools.run(&conda, &["clean", "--all", "--dry-run", "--json"], Duration::from_secs(300));
        if run.status != RunStatus::Success {
            return Err(native::failure_message(&run));
        }
        let preview = read_preview(&run.stdout, &run.command)?;
        Ok((conda, preview))
    }
}

impl Target for Conda {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.conda() {
            Some(conda) => Detection { available: true, details: conda.to_string_lossy().into_owned() },
            None => Detection::missing("conda.exe was not found on PATH or in CONDA_EXE."),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let (_conda, preview) = self.preview()?;
        let place = if preview.paths.is_empty() { "nothing to remove".to_string() } else { preview.paths.join(", ") };
        Ok(Analysis {
            estimated_bytes: Some(preview.estimated_bytes),
            details: format!("{place} (unused packages and tarballs; the index cache and logs are not included)"),
        })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let (conda, preview) = self.preview()?;
        if preview.paths.is_empty() {
            return Ok(CleanOutcome::skipped("Conda reports nothing to remove."));
        }
        let arguments = ["clean", "--all", "--yes", "--json"];
        let mut command = MeasuredCommand::new(&conda, &arguments);
        command.measure_paths = preview.paths.iter().map(PathBuf::from).collect();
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
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    #[test]
    fn falls_back_to_conda_exe_only_when_it_names_an_existing_conda_exe() {
        let temp = TempDir::new();
        let conda = temp.file(r"Scripts\conda.exe", 1).to_string_lossy().into_owned();
        let other = temp.file(r"Scripts\other.exe", 1).to_string_lossy().into_owned();
        assert_eq!(conda_from_variable(Some(&conda)), Some(PathBuf::from(&conda)));
        assert_eq!(conda_from_variable(Some(&other)), None);
        assert_eq!(conda_from_variable(Some(&format!(r"{}\Scripts\missing\conda.exe", temp.str()))), None);
        assert_eq!(conda_from_variable(Some(r"Scripts\conda.exe")), None);
        assert_eq!(conda_from_variable(None), None);
    }

    fn escape(path: &str) -> String {
        path.replace('\\', "\\\\")
    }

    struct Setup {
        _temp: TempDir,
        pkgs: String,
        preview: Arc<Mutex<String>>,
        target: Conda,
        calls: Calls,
    }

    fn setup() -> Setup {
        let temp = TempDir::new();
        temp.file(r"pkgs\old-1.0-0.conda", 2000);
        temp.file(r"pkgs\old-1.0-0\info\index.json", 500);
        temp.file(r"pkgs\cache\repodata.json", 100);
        temp.file(r"pkgs\used-2.0-0\info\index.json", 700);
        let pkgs = temp.path().join("pkgs").to_string_lossy().into_owned();
        let p = escape(&pkgs);
        let preview = Arc::new(Mutex::new(format!(
            r#"{{"success": true, "tarballs": {{"total_size": 2000, "pkgs_dirs": {{"{p}": ["old-1.0-0.conda"]}}}},
                "index_cache": {{"files": ["{p}\\cache"]}},
                "packages": {{"total_size": 500, "pkgs_dirs": {{"{p}": ["old-1.0-0"]}}}},
                "tempfiles": [], "logfiles": []}}"#
        )));
        let (shown, removed) = (preview.clone(), pkgs.clone());
        let (tools, calls) = fake_tools(&[("conda", &[r"C:\fake\conda.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            if arguments.contains(&"--dry-run") {
                // A dry run also prints the DryRunExit message as a second object.
                return ok.with_stdout(&format!("{}\n{{\"message\": \"Dry run. Exiting.\"}}", shown.lock().unwrap()));
            }
            let root = Path::new(&removed);
            std::fs::remove_file(root.join("old-1.0-0.conda")).unwrap();
            std::fs::remove_dir_all(root.join("old-1.0-0")).unwrap();
            std::fs::remove_dir_all(root.join("cache")).unwrap();
            ok.with_stdout("{\"success\": true}")
        });
        Setup { _temp: temp, pkgs, preview, target: Conda { tools, ..Conda::default() }, calls }
    }

    #[test]
    fn is_not_detected_without_conda() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        let target = Conda { tools, conda_exe_variable: Some(None), ..Conda::default() };
        assert_eq!(analyze_target(&target).status, Status::Skipped);
    }

    #[test]
    fn estimates_unused_packages_and_tarballs_from_the_dry_run() {
        let s = setup();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(2500));
        assert!(result.message.starts_with(&format!("{} (", s.pkgs)), "{}", result.message);
        assert!(calls_with(&s.calls, "--yes").is_empty());
    }

    #[test]
    fn measures_a_package_folder_once_even_when_conda_also_lists_a_folder_inside_it() {
        let s = setup();
        assert_eq!(s.target.preview().unwrap().1.paths, std::slice::from_ref(&s.pkgs));
    }

    #[test]
    fn runs_conda_clean_all_yes_json_and_never_force_pkgs_dirs() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&s.calls, "--yes"), [vec![r"C:\fake\conda.exe", "clean", "--all", "--yes", "--json"]]);
        assert_eq!(result.measured_bytes, Some(2600));
        assert!(Path::new(&s.pkgs).join(r"used-2.0-0\info\index.json").exists());
        assert!(calls_with(&s.calls, "--force-pkgs-dirs").is_empty() && calls_with(&s.calls, "-f").is_empty());
    }

    #[test]
    fn skips_cleanup_when_conda_reports_nothing_to_remove() {
        let s = setup();
        *s.preview.lock().unwrap() = r#"{"tarballs": {"total_size": 0, "pkgs_dirs": {}},
            "packages": {"total_size": 0, "pkgs_dirs": {}}, "index_cache": {"files": []}}"#
            .to_string();
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&s.calls, "--yes").is_empty());
    }

    #[test]
    fn refuses_a_protected_package_cache() {
        let s = setup();
        *s.preview.lock().unwrap() = format!(
            r#"{{"tarballs": {{"total_size": 0, "pkgs_dirs": {{}}}}, "packages": {{"total_size": 1, "pkgs_dirs": {{"{}": ["x"]}}}}}}"#,
            escape(&filesystem::local_app_data())
        );
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean the conda package cache"), "{}", result.message);
        assert!(calls_with(&s.calls, "--yes").is_empty());
    }

    #[test]
    fn fails_analysis_when_the_preview_has_no_package_section() {
        let s = setup();
        *s.preview.lock().unwrap() = r#"{"tarballs": {"total_size": 0, "pkgs_dirs": {}}}"#.to_string();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("'packages' is missing"), "{}", result.message);
    }
}
