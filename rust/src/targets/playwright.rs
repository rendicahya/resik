//! Playwright browsers target (playwright), from
//! DeveloperCleanup/Playwright.ps1 (https://playwright.dev/docs/browsers).
//!
//! Uses the Playwright CLI, verified against Playwright 1.63 (Python package):
//!   playwright uninstall --all   removes the browsers of every Playwright
//!                                installation from the shared browsers folder
//! There is no preview, so analysis measures the browser folders, which
//! Playwright names <browser>-<revision> (chromium-1234, ffmpeg-1011). Other
//! folders there, such as .links, are neither measured nor removed by
//! Playwright. Branded browsers (Google Chrome, Microsoft Edge) are not
//! affected.
//!
//! The browsers folder is PLAYWRIGHT_BROWSERS_PATH, else
//! %LOCALAPPDATA%\ms-playwright. PLAYWRIGHT_BROWSERS_PATH=0 keeps browsers
//! inside each project's node_modules, which Resik does not touch. The CLI is
//! playwright.exe (Python) or playwright.cmd (a global npm install) on PATH;
//! Resik never uses npx, which could download Playwright first.

use std::path::PathBuf;
use std::time::Duration;

use super::Env;
use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::Tools;

const IN_PROJECTS: &str = "PLAYWRIGHT_BROWSERS_PATH=0: browsers are kept inside each project.";

/// A Playwright browser folder name, `^[a-z][a-z0-9_-]*-\d+$` (case-sensitive).
pub fn is_browser_folder_name(name: &str) -> bool {
    let Some((prefix, revision)) = name.rsplit_once('-') else { return false };
    let mut chars = prefix.chars();
    !revision.is_empty()
        && revision.chars().all(|c| c.is_ascii_digit())
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// The browser folders in `path` (links left out), sorted ordinally.
pub fn browser_folders(path: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(path) else { return Vec::new() };
    let mut found: Vec<String> = entries
        .flatten()
        .filter(|e| {
            std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir() && !filesystem::is_reparse(&m))
                && is_browser_folder_name(&e.file_name().to_string_lossy())
        })
        .map(|e| e.path().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

pub struct Playwright {
    meta: TargetMeta,
    pub(super) tools: Tools,
    pub(super) env: Env,
}

impl Default for Playwright {
    fn default() -> Self {
        Playwright {
            meta: TargetMeta::new(
                "playwright",
                "Playwright browsers",
                Category::Developer,
                Risk::Medium,
                "Uninstalls the browsers that Playwright downloaded (Chromium, Firefox, WebKit, FFmpeg) for every \
                 Playwright installation, by running \"playwright uninstall --all\". These are browser installations, \
                 not a cache: Playwright tests and scripts stop working until you run \"playwright install\" again, \
                 which downloads them again and needs an internet connection. Google Chrome and Microsoft Edge are \
                 not affected.",
            ),
            tools: Tools::default(),
            env: Env::default(),
        }
    }
}

impl Playwright {
    fn executable(&self) -> Option<PathBuf> {
        self.tools.resolve("playwright", ".exe").or_else(|| self.tools.resolve("playwright", ".cmd"))
    }

    /// The validated browsers folder, or `None` when browsers are kept inside
    /// each project (PLAYWRIGHT_BROWSERS_PATH=0).
    fn browsers_directory(&self) -> Result<Option<String>, String> {
        let configured = self.env.var("PLAYWRIGHT_BROWSERS_PATH");
        if configured.as_deref() == Some("0") {
            return Ok(None);
        }
        let configured = configured.unwrap_or_else(|| super::join(&filesystem::local_app_data(), "ms-playwright"));
        let path = filesystem::expand_configured_path(&configured).trim_end_matches('\\').to_string();
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Refusing to clean Playwright browsers: {issue}"));
        }
        Ok(Some(crate::util::full_path(&path).unwrap_or(path)))
    }
}

impl Target for Playwright {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.executable() {
            Some(playwright) => Detection { available: true, details: playwright.to_string_lossy().into_owned() },
            None => Detection::missing(
                "The playwright command was not found on PATH. In a Node.js project, remove browsers with \"npx \
                 playwright uninstall --all\".",
            ),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let Some(browsers) = self.browsers_directory()? else {
            return Ok(Analysis { estimated_bytes: Some(0), details: IN_PROJECTS.to_string() });
        };
        let folders = browser_folders(&browsers);
        if folders.is_empty() {
            return Ok(Analysis { estimated_bytes: Some(0), details: format!("No browsers in {browsers}") });
        }
        let paths: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
        let size = filesystem::measure_path_set(&paths);
        let names: Vec<String> =
            paths.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
        let mut details = format!("{browsers} ({})", names.join(", "));
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let playwright = self.executable().ok_or("The playwright command was not found on PATH.")?;
        let Some(browsers) = self.browsers_directory()? else {
            return Ok(CleanOutcome::skipped(IN_PROJECTS));
        };
        let folders = browser_folders(&browsers);
        if folders.is_empty() {
            return Ok(CleanOutcome::skipped(&format!("No browsers in {browsers}; nothing to clean.")));
        }
        // A browser that is running cannot be deleted; expect_empty reports that.
        let arguments = ["uninstall", "--all"];
        let mut command = MeasuredCommand::new(&playwright, &arguments);
        command.measure_paths = folders.iter().map(PathBuf::from).collect();
        command.free_space_path = Some(browsers);
        command.timeout = Duration::from_secs(1800);
        command.expect_empty = true;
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
    use crate::native::testing::{Calls, fake_tools};
    use crate::native::{NativeRun, RunStatus};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    struct Setup {
        temp: TempDir,
        browsers: String,
        partial: Arc<Mutex<bool>>,
        target: Playwright,
        calls: Calls,
    }

    fn setup() -> Setup {
        let temp = TempDir::new();
        temp.file(r"ms-playwright\chromium-1234\chrome.exe", 4000);
        temp.file(r"ms-playwright\chromium_headless_shell-1234\shell.exe", 2000);
        temp.file(r"ms-playwright\ffmpeg-1011\ffmpeg.exe", 500);
        temp.file(r"ms-playwright\.links\abc", 10);
        temp.file(r"ms-playwright\notes\keep.txt", 30);
        let browsers = temp.path().join("ms-playwright").to_string_lossy().into_owned();
        let partial = Arc::new(Mutex::new(false));
        let (folder, only_ffmpeg) = (browsers.clone(), partial.clone());
        let (mut tools, calls) = fake_tools(&[], move |file, arguments| {
            assert_eq!(arguments, ["uninstall", "--all"]);
            if *only_ffmpeg.lock().unwrap() {
                std::fs::remove_dir_all(format!(r"{folder}\ffmpeg-1011")).unwrap();
            } else {
                for path in browser_folders(&folder) {
                    std::fs::remove_dir_all(path).unwrap();
                }
            }
            NativeRun::fake(file, arguments, RunStatus::Success, "")
        });
        tools.resolve = Some(Box::new(|name, extension| {
            if name == "playwright" && extension == ".exe" {
                vec![PathBuf::from(r"C:\fake\playwright.exe")]
            } else {
                Vec::new()
            }
        }));
        let target =
            Playwright { tools, env: Env::fake(&[("PLAYWRIGHT_BROWSERS_PATH", &browsers)]), ..Playwright::default() };
        Setup { temp, browsers, partial, target, calls }
    }

    #[test]
    fn is_not_detected_without_the_playwright_command_and_points_to_npx() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        let result = analyze_target(&Playwright { tools, ..Playwright::default() });
        assert_eq!(result.status, Status::Skipped);
        assert!(result.message.contains("npx playwright uninstall --all"), "{}", result.message);
    }

    #[test]
    fn also_finds_playwright_cmd_from_a_global_npm_install() {
        let (mut tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        tools.resolve = Some(Box::new(|name, extension| {
            if name == "playwright" && extension == ".cmd" {
                vec![PathBuf::from(r"C:\fake\playwright.cmd")]
            } else {
                Vec::new()
            }
        }));
        let target = Playwright { tools, ..Playwright::default() };
        assert_eq!(target.executable(), Some(PathBuf::from(r"C:\fake\playwright.cmd")));
    }

    #[test]
    fn measures_only_the_browser_folders() {
        let s = setup();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(6500));
        assert_eq!(
            result.message,
            format!("{} (chromium-1234, chromium_headless_shell-1234, ffmpeg-1011)", s.browsers)
        );
        assert!(s.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn defaults_to_localappdata_ms_playwright() {
        let target = Playwright { env: Env::fake(&[]), ..Playwright::default() };
        assert_eq!(
            target.browsers_directory().unwrap(),
            Some(format!(r"{}\ms-playwright", filesystem::local_app_data()))
        );
    }

    #[test]
    fn leaves_browsers_kept_inside_projects_alone() {
        let s = setup();
        let target = Playwright { env: Env::fake(&[("PLAYWRIGHT_BROWSERS_PATH", "0")]), ..s.target };
        assert!(analyze_target(&target).message.starts_with("PLAYWRIGHT_BROWSERS_PATH=0"));
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(s.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn runs_playwright_uninstall_all_and_keeps_other_folders() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(s.calls.lock().unwrap()[0][1..], ["uninstall", "--all"]);
        assert_eq!(result.measured_bytes, Some(6500));
        assert!(s.temp.path().join(r"ms-playwright\notes\keep.txt").exists());
    }

    #[test]
    fn reports_partial_success_when_a_browser_could_not_be_removed() {
        let s = setup();
        *s.partial.lock().unwrap() = true;
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::PartialSuccess);
    }

    #[test]
    fn refuses_a_protected_browsers_folder() {
        let s = setup();
        let target =
            Playwright { env: Env::fake(&[("PLAYWRIGHT_BROWSERS_PATH", &filesystem::local_app_data())]), ..s.target };
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean Playwright browsers"), "{}", result.message);
        assert!(s.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn browser_folder_names() {
        assert!(is_browser_folder_name("chromium-1234"));
        assert!(is_browser_folder_name("chromium_headless_shell-1234"));
        assert!(is_browser_folder_name("firefox-beta-1471"));
        assert!(!is_browser_folder_name("Chromium-1234"));
        assert!(!is_browser_folder_name(".links"));
        assert!(!is_browser_folder_name("notes"));
        assert!(!is_browser_folder_name("ffmpeg-"));
        assert!(!is_browser_folder_name("webkit-22.04-1"));
    }
}
