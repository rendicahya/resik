//! Closing running apps whose files a target deletes, from Core/Process.ps1.
//!
//! Apps keep their caches open, so a target that deletes an app's files can
//! ask to close the app first instead of being skipped. An app is described by
//! `AppSpec`:
//!   process_names     executable names without .exe ("*" for any name, with
//!                     path_like)
//!   path_like         wildcard patterns the executable path must match,
//!                     because a name alone can be ambiguous: Playwright's
//!                     Chromium is chrome.exe, and the Claude Code CLI is
//!                     claude.exe like the Claude desktop app
//!   lock_file         a file the app keeps locked while it runs (Chromium's
//!                     User Data\lockfile), which finds the app wherever it is
//!                     installed
//!   include_children  also stop child processes (NetBeans runs in java.exe,
//!                     started by its launcher)
//! Only processes in this Windows session are counted or stopped, so another
//! signed-in user's apps are never touched.
//!
//! The question is always asked: "accept all" answers questions about what to
//! delete, not about closing apps, and --force never answers it. Without a
//! terminal the target is skipped.

use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::os::windows::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use crate::model::{CleanContext, CleanOutcome};
use crate::util::wildcard_match;
use crate::win::{self, ProcessInfo};

/// The default cost of closing an app, for `AppControl::close_for_cleanup`.
#[cfg(test)]
pub const UNSAVED_WORK: &str = "Unsaved work in it is lost.";

#[derive(Clone, Debug)]
pub struct AppSpec {
    pub display_name: String,
    pub process_names: Vec<String>,
    pub path_like: Vec<String>,
    /// Empty when the app has none.
    pub lock_file: String,
    pub include_children: bool,
}

impl AppSpec {
    /// Panics when `process_names` has "*" but `path_like` is empty, like
    /// New-ResikAppSpec, because that would match every process.
    pub fn new(display_name: &str, process_names: &[&str], path_like: &[&str]) -> Self {
        assert!(
            !(process_names.contains(&"*") && path_like.is_empty()),
            "An app matched by any process name needs PathLike ({display_name})."
        );
        AppSpec {
            display_name: display_name.to_string(),
            process_names: process_names.iter().map(|s| s.to_string()).collect(),
            path_like: path_like.iter().map(|s| s.to_string()).collect(),
            lock_file: String::new(),
            include_children: false,
        }
    }

    pub fn lock_file(mut self, path: &str) -> Self {
        self.lock_file = path.to_string();
        self
    }

    pub fn include_children(mut self) -> Self {
        self.include_children = true;
        self
    }
}

/// True when `path` exists and another process holds it open without
/// sharing it.
pub fn is_file_locked(path: &str) -> bool {
    if !std::path::Path::new(path).is_file() {
        return false;
    }
    // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
    match OpenOptions::new().read(true).share_mode(0x7).open(path) {
        Ok(_) => false,
        Err(error) => error.kind() != ErrorKind::NotFound,
    }
}

/// A process's name the way Get-Process shows it: without ".exe".
fn process_name(exe_name: &str) -> &str {
    match exe_name.len().checked_sub(4) {
        Some(at) if exe_name.is_char_boundary(at) && exe_name[at..].eq_ignore_ascii_case(".exe") => &exe_name[..at],
        _ => exe_name,
    }
}

/// The IDs of the app's processes among `processes`: those in `own_session`,
/// other than `own_id`, whose executable path matches `path_like` when it is
/// given. A process whose session or path cannot be read does not match.
pub fn select_app_processes(
    app: &AppSpec,
    processes: &[ProcessInfo],
    own_id: u32,
    own_session: Option<u32>,
    session: impl Fn(u32) -> Option<u32>,
    path: impl Fn(u32) -> Option<String>,
) -> Vec<u32> {
    let mut found = Vec::new();
    for process in processes {
        let name = process_name(&process.exe_name);
        if process.id == own_id || !app.process_names.iter().any(|pattern| wildcard_match(pattern, name)) {
            continue;
        }
        if own_session.is_none() || session(process.id) != own_session {
            continue;
        }
        if !app.path_like.is_empty() {
            let Some(executable) = path(process.id) else { continue };
            if !app.path_like.iter().any(|pattern| wildcard_match(pattern, &executable)) {
                continue;
            }
        }
        found.push(process.id);
    }
    found
}

/// The app's processes running in this session.
pub fn app_processes(app: &AppSpec) -> Vec<u32> {
    let own_id = std::process::id();
    select_app_processes(
        app,
        &win::processes(),
        own_id,
        win::process_session(own_id),
        win::process_session,
        win::process_path,
    )
}

/// The processes to stop for `matched`: those, and with `include_children`
/// the processes each of them started.
pub fn ids_to_stop(app: &AppSpec, matched: &[u32], processes: &[ProcessInfo]) -> Vec<u32> {
    let mut ids = Vec::new();
    for &id in matched {
        ids.push(id);
        if app.include_children {
            ids.extend(processes.iter().filter(|p| p.parent_id == id && p.id != id).map(|p| p.id));
        }
    }
    ids
}

pub fn is_app_running(app: &AppSpec) -> bool {
    !app_processes(app).is_empty() || (!app.lock_file.is_empty() && is_file_locked(&app.lock_file))
}

/// Stops the app's processes (and their children with `include_children`)
/// and waits up to ten seconds for the app to stop running.
pub fn stop_app_processes(app: &AppSpec) {
    let processes = win::processes();
    let matched = app_processes(app);
    for id in ids_to_stop(app, &matched, &processes) {
        win::terminate_process(id);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while is_app_running(app) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The sentence an analysis adds while the app runs.
pub fn running_note(app: &AppSpec) -> String {
    format!("{} is running; Resik will ask to close it before cleaning", app.display_name)
}

pub type RunningFn = dyn Fn(&AppSpec) -> bool + Send + Sync;
pub type StopFn = dyn Fn(&AppSpec) + Send + Sync;
pub type AskFn = dyn Fn(&str) -> bool + Send + Sync;

/// How a target finds out whether an app runs, stops it, and asks the user
/// questions. The fields are `None` outside tests, which means the real
/// processes and the console; tests set them, as the PowerShell tests mock
/// Test-ResikAppRunning, Stop-ResikAppProcess, and Read-ResikConfirmation. In
/// test builds a field that is not set panics, so a test can never stop a
/// real app or wait for the console.
#[derive(Default)]
pub struct AppControl {
    pub running: Option<Box<RunningFn>>,
    pub stop: Option<Box<StopFn>>,
    pub ask: Option<Box<AskFn>>,
}

impl AppControl {
    pub fn is_running(&self, app: &AppSpec) -> bool {
        match &self.running {
            Some(running) => running(app),
            None if cfg!(test) => panic!("A test did not say whether {} runs.", app.display_name),
            None => is_app_running(app),
        }
    }

    pub fn stop(&self, app: &AppSpec) {
        match &self.stop {
            Some(stop) => stop(app),
            None if cfg!(test) => panic!("A test tried to stop {}.", app.display_name),
            None => stop_app_processes(app),
        }
    }

    /// A yes/no question; only "y" or "yes" confirms.
    pub fn ask(&self, prompt: &str) -> bool {
        match &self.ask {
            Some(ask) => ask(prompt),
            None if cfg!(test) => panic!("A test asked a question it gave no answer to: {prompt}"),
            None => crate::console::confirm(prompt),
        }
    }

    /// `None` when the app is not running, or was closed after the user
    /// agreed; otherwise a Skipped outcome for the target to return. `label`
    /// says what cannot be deleted while the app runs, such as "its cache";
    /// `consequence` what closing the app costs the user.
    pub fn close_for_cleanup(
        &self,
        context: &CleanContext,
        app: &AppSpec,
        label: &str,
        consequence: &str,
    ) -> Option<CleanOutcome> {
        let name = &app.display_name;
        if !self.is_running(app) {
            return None;
        }
        if !context.can_prompt {
            return Some(CleanOutcome::skipped(&format!(
                "{name} is running. Close {name} first, or run Resik in a terminal so it can offer to. Nothing was \
                 removed."
            )));
        }
        if !self.ask(&format!("{name} is running, so {label} cannot be deleted. Close {name} now? {consequence} [y/N]"))
        {
            return Some(CleanOutcome::skipped(&format!("You kept {name} open. Nothing was removed.")));
        }
        println!("Closing {name}...");
        self.stop(app);
        if self.is_running(app) {
            return Some(CleanOutcome::skipped(&format!(
                "{name} could not be closed. Close it yourself, then try again. Nothing was removed."
            )));
        }
        None
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// A fake app that runs while `open` is true; stopping it closes it
    /// unless `stubborn`. Every question gets `answer`, or the answer for the
    /// first prompt that starts with a given text.
    #[derive(Clone, Default)]
    pub struct FakeApps {
        pub open: Arc<AtomicBool>,
        pub stubborn: Arc<AtomicBool>,
        pub stops: Arc<Mutex<Vec<String>>>,
        pub prompts: Arc<Mutex<Vec<String>>>,
        pub answers: Arc<Mutex<Vec<(String, bool)>>>,
        pub default_answer: Arc<AtomicBool>,
        pub checks: Arc<AtomicUsize>,
    }

    impl FakeApps {
        /// Not running; every question answered yes.
        pub fn new() -> Self {
            let apps = FakeApps::default();
            apps.default_answer.store(true, Ordering::SeqCst);
            apps
        }

        pub fn set_open(&self, open: bool) {
            self.open.store(open, Ordering::SeqCst);
        }

        pub fn answer_all(&self, answer: bool) {
            self.default_answer.store(answer, Ordering::SeqCst);
        }

        /// The answer to prompts that start with `prefix`.
        pub fn answer(&self, prefix: &str, answer: bool) {
            self.answers.lock().unwrap().push((prefix.to_string(), answer));
        }

        pub fn prompts(&self) -> Vec<String> {
            self.prompts.lock().unwrap().clone()
        }

        pub fn stops(&self) -> Vec<String> {
            self.stops.lock().unwrap().clone()
        }

        pub fn control(&self) -> AppControl {
            let (open, checks) = (self.open.clone(), self.checks.clone());
            let (open2, stubborn, stops) = (self.open.clone(), self.stubborn.clone(), self.stops.clone());
            let (prompts, answers, default) = (self.prompts.clone(), self.answers.clone(), self.default_answer.clone());
            AppControl {
                running: Some(Box::new(move |_| {
                    checks.fetch_add(1, Ordering::SeqCst);
                    open.load(Ordering::SeqCst)
                })),
                stop: Some(Box::new(move |app| {
                    stops.lock().unwrap().push(app.process_names.join(","));
                    if !stubborn.load(Ordering::SeqCst) {
                        open2.store(false, Ordering::SeqCst);
                    }
                })),
                ask: Some(Box::new(move |prompt| {
                    prompts.lock().unwrap().push(prompt.to_string());
                    let answers = answers.lock().unwrap();
                    answers
                        .iter()
                        .find(|(prefix, _)| prompt.starts_with(prefix.as_str()))
                        .map(|(_, answer)| *answer)
                        .unwrap_or_else(|| default.load(Ordering::SeqCst))
                })),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::FakeApps;
    use super::*;
    use crate::model::Status;
    use crate::test_support::TempDir;

    fn process(id: u32, parent_id: u32, exe_name: &str) -> ProcessInfo {
        ProcessInfo { id, parent_id, exe_name: exe_name.to_string() }
    }

    #[test]
    #[should_panic(expected = "needs PathLike")]
    fn refuses_to_match_any_process_name_without_a_path_pattern() {
        AppSpec::new("App", &["*"], &[]);
    }

    /// Process 3 runs in another session.
    fn chrome_session(id: u32) -> Option<u32> {
        Some(if id == 3 { 2 } else { 1 })
    }

    /// Process 2 is Playwright's Chromium; the path of 4 cannot be read.
    fn chrome_path(id: u32) -> Option<String> {
        match id {
            1 | 3 => Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_string()),
            2 => Some(r"C:\Users\u\AppData\Local\ms-playwright\chromium-1\chrome.exe".to_string()),
            _ => None,
        }
    }

    fn chrome_processes() -> Vec<ProcessInfo> {
        vec![
            process(1, 0, "chrome.exe"),
            process(2, 0, "chrome.exe"),
            process(3, 0, "chrome.exe"),
            process(4, 0, "CHROME.EXE"),
            process(5, 0, "chromedriver.exe"),
            process(99, 0, "chrome.exe"),
        ]
    }

    #[test]
    fn counts_only_processes_in_this_session() {
        let app = AppSpec::new("Chrome", &["chrome"], &[]);
        assert_eq!(
            select_app_processes(&app, &chrome_processes(), 99, Some(1), chrome_session, chrome_path),
            [1, 2, 4]
        );
    }

    #[test]
    fn keeps_only_executables_matching_the_path_patterns() {
        let app = AppSpec::new("Chrome", &["chrome"], &[r"*\Google\Chrome\Application\chrome.exe"]);
        assert_eq!(select_app_processes(&app, &chrome_processes(), 99, Some(1), chrome_session, chrome_path), [1]);
    }

    #[test]
    fn matches_any_name_by_path() {
        let processes = vec![process(1, 0, "game.exe"), process(2, 0, "other.exe")];
        let app = AppSpec::new("Play Games", &["*"], &[r"*\Google\Play Games\*"]);
        let path =
            |id: u32| Some(if id == 1 { r"C:\Google\Play Games\game.exe" } else { r"C:\x\other.exe" }.to_string());
        assert_eq!(select_app_processes(&app, &processes, 0, Some(1), |_| Some(1), path), [1]);
    }

    #[test]
    fn is_running_while_the_lock_file_is_held_open() {
        let temp = TempDir::new();
        let lock = temp.file("lockfile", 1);
        let app = AppSpec::new("App", &["resik-no-such-app"], &[]).lock_file(&lock.to_string_lossy());
        let held = OpenOptions::new().read(true).write(true).share_mode(0).open(&lock).unwrap();
        assert!(is_app_running(&app));
        drop(held);
        assert!(!is_app_running(&app));
    }

    #[test]
    fn is_not_running_when_the_lock_file_is_missing() {
        let temp = TempDir::new();
        let missing = temp.path().join("missing-lockfile");
        let app = AppSpec::new("App", &["resik-no-such-app"], &[]).lock_file(&missing.to_string_lossy());
        assert!(!is_app_running(&app));
    }

    #[test]
    fn finds_this_test_process_by_name_but_never_counts_itself() {
        let own = std::process::id();
        let me = win::processes().into_iter().find(|p| p.id == own).expect("own process in the snapshot");
        let app = AppSpec::new("Tests", &[process_name(&me.exe_name)], &[]);
        assert!(!app_processes(&app).contains(&own));
        assert!(win::process_path(own).is_some_and(|p| p.to_lowercase().ends_with(".exe")));
    }

    #[test]
    fn stops_children_only_with_include_children() {
        let processes = vec![process(101, 1, "app.exe"), process(555, 101, "java.exe"), process(7, 1, "x.exe")];
        let app = AppSpec::new("App", &["app"], &[]);
        assert_eq!(ids_to_stop(&app, &[101], &processes), [101]);
        assert_eq!(ids_to_stop(&app.include_children(), &[101], &processes), [101, 555]);
    }

    fn prompting() -> CleanContext {
        CleanContext { can_prompt: true, accept_all: false }
    }

    fn app() -> AppSpec {
        AppSpec::new("App", &["app"], &[])
    }

    #[test]
    fn does_nothing_when_the_app_is_not_running() {
        let apps = FakeApps::new();
        assert!(apps.control().close_for_cleanup(&prompting(), &app(), "its cache", UNSAVED_WORK).is_none());
        assert!(apps.prompts().is_empty());
    }

    #[test]
    fn closes_the_app_after_the_user_agrees() {
        let apps = FakeApps::new();
        apps.set_open(true);
        assert!(apps.control().close_for_cleanup(&prompting(), &app(), "its cache", UNSAVED_WORK).is_none());
        assert_eq!(
            apps.prompts(),
            ["App is running, so its cache cannot be deleted. Close App now? Unsaved work in it is lost. [y/N]"]
        );
        assert_eq!(apps.stops(), ["app"]);
    }

    #[test]
    fn keeps_the_app_open_when_declined() {
        let apps = FakeApps::new();
        apps.set_open(true);
        apps.answer_all(false);
        let refusal = apps.control().close_for_cleanup(&prompting(), &app(), "its cache", UNSAVED_WORK).unwrap();
        assert_eq!(refusal.details, "You kept App open. Nothing was removed.");
        assert!(apps.stops().is_empty());
    }

    #[test]
    fn asks_even_after_accept_all() {
        let apps = FakeApps::new();
        apps.set_open(true);
        let all = CleanContext { can_prompt: true, accept_all: true };
        apps.control().close_for_cleanup(&all, &app(), "its cache", UNSAVED_WORK);
        assert_eq!(apps.prompts().len(), 1);
    }

    #[test]
    fn never_stops_the_app_without_a_terminal() {
        let apps = FakeApps::new();
        apps.set_open(true);
        let refusal = apps.control().close_for_cleanup(&CleanContext::default(), &app(), "its cache", UNSAVED_WORK);
        assert_eq!(refusal.unwrap().status, Status::Skipped);
        assert!(apps.prompts().is_empty());
        assert!(apps.stops().is_empty());
    }

    #[test]
    fn reports_an_app_that_would_not_close() {
        let apps = FakeApps::new();
        apps.set_open(true);
        apps.stubborn.store(true, std::sync::atomic::Ordering::SeqCst);
        let refusal = apps.control().close_for_cleanup(&prompting(), &app(), "its cache", UNSAVED_WORK).unwrap();
        assert!(refusal.details.starts_with("App could not be closed."), "{}", refusal.details);
    }
}
