//! Running external tools safely.
//!
//! Executables are resolved to a full path first, arguments are passed as a
//! list (std quotes them for the MSVC parser; nothing is built into a shell
//! command string), and every run reports one of the `RunStatus` values. On
//! timeout or Ctrl+C the whole process tree is stopped, since a `.cmd` starts
//! further processes.

use std::collections::HashSet;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::util::expand_env_vars;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    /// The process exited with code 0.
    Success,
    /// The executable does not exist.
    NotFound,
    /// The process could not be started.
    StartFailed,
    /// The process exceeded its timeout and was stopped.
    TimedOut,
    /// The process exited with a nonzero code.
    NonZeroExit,
}

#[derive(Clone, Debug)]
pub struct NativeRun {
    /// The file name and arguments, for messages.
    pub command: String,
    pub file_path: PathBuf,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub message: String,
    pub duration: Duration,
}

/// Stands in for `run` in tests, which must not start real tools.
pub type Runner = dyn Fn(&Path, &[&str]) -> NativeRun + Send + Sync;

impl NativeRun {
    /// A finished run with the given status and stderr, for test runners.
    #[cfg(test)]
    pub fn fake(file_path: &Path, arguments: &[&str], status: RunStatus, stderr: &str) -> NativeRun {
        let file_name = file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let command =
            std::iter::once(file_name.as_str()).chain(arguments.iter().copied()).collect::<Vec<_>>().join(" ");
        let (exit_code, message) = match status {
            RunStatus::Success => (Some(0), String::new()),
            _ => (Some(1), format!("{command} exited with code 1.")),
        };
        NativeRun {
            command,
            file_path: file_path.to_path_buf(),
            status,
            exit_code,
            stdout: String::new(),
            stderr: stderr.to_string(),
            message,
            duration: Duration::ZERO,
        }
    }

    /// The same run with `stdout` as its output, for test runners.
    #[cfg(test)]
    pub fn with_stdout(mut self, stdout: &str) -> NativeRun {
        self.stdout = stdout.to_string();
        self
    }

    /// A failed run with the given status, message, and stderr, for test runners.
    #[cfg(test)]
    pub fn failed(file_path: &Path, arguments: &[&str], status: RunStatus, message: &str, stderr: &str) -> NativeRun {
        let mut run = NativeRun::fake(file_path, arguments, status, stderr);
        run.message = message.to_string();
        run
    }
}

/// The full path of the first `<name><extension>` found on PATH, or `None`.
/// Only rooted folders count, in PATH order, and the current folder is never
/// searched. Use ".cmd" or ".bat" only for tools that ship as batch files;
/// `run` restricts the arguments passed to them.
pub fn resolve_executable(name: &str, extension: &str) -> Option<PathBuf> {
    let valid_name = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    assert!(valid_name, "invalid executable name '{name}'");
    assert!(matches!(extension, ".exe" | ".cmd" | ".bat"), "invalid extension '{extension}'");

    let file_name = format!("{name}{extension}");
    let path = std::env::var("PATH").unwrap_or_default();
    for entry in path.split(';') {
        let folder = expand_env_vars(entry.trim().trim_matches('"'));
        if folder.is_empty() {
            continue;
        }
        let folder = Path::new(&folder);
        if !folder.has_root() {
            continue;
        }
        let candidate = folder.join(&file_name);
        if candidate.is_file() {
            return std::path::absolute(&candidate).ok();
        }
    }
    None
}

/// Every `<name><extension>` on PATH, in PATH order, like
/// `Get-Command -All`; the current folder is never searched.
pub fn resolve_all(name: &str, extension: &str) -> Vec<PathBuf> {
    let file_name = format!("{name}{extension}");
    let mut found: Vec<PathBuf> = Vec::new();
    for entry in std::env::var("PATH").unwrap_or_default().split(';') {
        let folder = expand_env_vars(entry.trim().trim_matches('"'));
        if folder.is_empty() || !Path::new(&folder).has_root() {
            continue;
        }
        let candidate = Path::new(&folder).join(&file_name);
        if candidate.is_file()
            && let Ok(path) = std::path::absolute(&candidate)
            && !found.iter().any(|f| crate::util::eq_ignore_case(&f.to_string_lossy(), &path.to_string_lossy()))
        {
            found.push(path);
        }
    }
    found
}

pub type ResolveFn = dyn Fn(&str, &str) -> Vec<PathBuf> + Send + Sync;

/// How a target finds and runs its tool. Outside tests both fields are
/// `None`: PATH (`resolve_all`) and `run`. Tests set them, as the PowerShell
/// tests mock Resolve-ResikExecutable and Invoke-ResikNativeCommand; in test
/// builds an unset field panics unless `real` is set (only by tests that
/// first point the real tool at a temporary folder), so a test can never
/// start a real tool by accident.
#[derive(Default)]
pub struct Tools {
    /// All matches for a name and extension, in PATH order.
    pub resolve: Option<Box<ResolveFn>>,
    pub run: Option<Box<Runner>>,
    pub real: bool,
}

impl Tools {
    fn check_real(&self, what: &str) {
        assert!(!cfg!(test) || self.real, "A test did not fake {what}.");
    }

    /// Every match on PATH, in order.
    pub fn resolve_all(&self, name: &str, extension: &str) -> Vec<PathBuf> {
        match &self.resolve {
            Some(resolve) => resolve(name, extension),
            None => {
                self.check_real(&format!("finding {name}{extension}"));
                resolve_all(name, extension)
            }
        }
    }

    /// The first match on PATH, like `resolve_executable`.
    pub fn resolve(&self, name: &str, extension: &str) -> Option<PathBuf> {
        match &self.resolve {
            Some(resolve) => resolve(name, extension).into_iter().next(),
            None => {
                self.check_real(&format!("finding {name}{extension}"));
                resolve_executable(name, extension)
            }
        }
    }

    pub fn run(&self, file_path: &Path, arguments: &[&str], timeout: Duration) -> NativeRun {
        self.run_in(file_path, arguments, timeout, None)
    }

    pub fn run_in(
        &self,
        file_path: &Path,
        arguments: &[&str],
        timeout: Duration,
        working_directory: Option<&Path>,
    ) -> NativeRun {
        match &self.run {
            Some(runner) => {
                note_working_directory(working_directory);
                runner(file_path, arguments)
            }
            None => {
                self.check_real(&format!("running {}", file_path.display()));
                run(file_path, arguments, timeout, working_directory)
            }
        }
    }

    /// The runner to give `MeasuredCommand`.
    pub fn runner(&self) -> Option<&Runner> {
        if self.run.is_none() {
            self.check_real("a clean command");
        }
        self.run.as_deref()
    }
}

#[cfg(test)]
thread_local! {
    static WORKING_DIRECTORIES: std::cell::RefCell<Vec<Option<PathBuf>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// In test builds, records the working directory a faked run was given, so
/// tests can check it (`testing::working_directories`).
pub fn note_working_directory(_folder: Option<&Path>) {
    #[cfg(test)]
    WORKING_DIRECTORIES.with(|w| w.borrow_mut().push(_folder.map(Path::to_path_buf)));
}

/// The one non-empty line a successful run printed, trimmed; an error when
/// the run failed or printed something else.
pub fn single_line(run: &NativeRun) -> Result<String, String> {
    if run.status != RunStatus::Success {
        return Err(failure_message(run));
    }
    let lines: Vec<&str> = run.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match lines.as_slice() {
        [line] => Ok(line.to_string()),
        _ => Err(format!("Unexpected output from '{}'.", run.command)),
    }
}

/// cmd.exe re-parses the arguments of .cmd and .bat files, so only plain
/// tokens without spaces, quotes, or cmd.exe metacharacters are allowed.
pub fn is_batch_safe_argument(argument: &str) -> bool {
    !argument.is_empty() && argument.chars().all(|c| c.is_ascii_alphanumeric() || "_.:\\/*=+,@~-".contains(c))
}

/// The folder to run project-aware tools (pnpm, Yarn, Go) in, so they use the
/// user's global configuration rather than a project's.
pub fn tool_working_directory() -> PathBuf {
    PathBuf::from(crate::win::user_profile())
}

/// Process IDs Resik started that are still running, stopped on Ctrl+C.
fn running() -> &'static Mutex<HashSet<u32>> {
    static RUNNING: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Stops a process and the processes it started (taskkill /T).
fn stop_process_tree(pid: u32) {
    let taskkill = Path::new(&crate::win::system_folder()).join("taskkill.exe");
    if taskkill.is_file() {
        let _ = Command::new(taskkill)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

unsafe extern "system" fn on_console_control(_event: u32) -> crate::win::Bool {
    let pids: Vec<u32> = running().lock().map(|set| set.iter().copied().collect()).unwrap_or_default();
    for pid in pids {
        stop_process_tree(pid);
    }
    // Let the default handler end Resik.
    0
}

/// Installs the Ctrl+C handler that stops the tools Resik started; children
/// run without a console window, so they never see Ctrl+C themselves.
fn install_control_handler() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| crate::win::add_control_handler(on_console_control));
}

fn read_in_background(stream: Option<impl Read + Send + 'static>) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    if let Some(mut stream) = stream {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.read_to_end(&mut bytes);
            let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
        });
    }
    receiver
}

/// Runs an executable and captures its output, exit code, and duration.
///
/// `file_path` must be the full path of an executable, usually from
/// `resolve_executable`. Standard input is empty so the process cannot wait
/// for input. Output is decoded as UTF-8. `working_directory` gives tools
/// that read project files a neutral folder.
pub fn run(file_path: &Path, arguments: &[&str], timeout: Duration, working_directory: Option<&Path>) -> NativeRun {
    let file_name = file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let command = std::iter::once(file_name.as_str()).chain(arguments.iter().copied()).collect::<Vec<_>>().join(" ");
    let mut result = NativeRun {
        command: command.clone(),
        file_path: file_path.to_path_buf(),
        status: RunStatus::NotFound,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        message: String::new(),
        duration: Duration::ZERO,
    };

    if !file_path.is_absolute() || !file_path.is_file() {
        result.message = format!("Executable not found: {}", file_path.display());
        return result;
    }
    let extension = file_path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if (extension == "cmd" || extension == "bat")
        && let Some(unsafe_argument) = arguments.iter().find(|a| !is_batch_safe_argument(a))
    {
        result.status = RunStatus::StartFailed;
        result.message =
            format!("Refusing to pass '{unsafe_argument}' to a batch file, because cmd.exe would re-parse it.");
        return result;
    }

    install_control_handler();
    let mut process = Command::new(file_path);
    process
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(folder) = working_directory {
        process.current_dir(folder);
    }

    let started = Instant::now();
    let mut child: Child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            result.status = RunStatus::StartFailed;
            result.message = format!("Could not start {command}: {}", crate::util::io_reason(&error));
            return result;
        }
    };
    let pid = child.id();
    if let Ok(mut set) = running().lock() {
        set.insert(pid);
    }
    let stdout = read_in_background(child.stdout.take());
    let stderr = read_in_background(child.stderr.take());

    let deadline = started + timeout;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => break None,
        }
    };

    match exit {
        Some(status) => {
            result.exit_code = status.code();
            if status.success() {
                result.status = RunStatus::Success;
            } else {
                result.status = RunStatus::NonZeroExit;
                result.message = format!("{command} exited with code {}.", status.code().unwrap_or(-1));
            }
        }
        None => {
            stop_process_tree(pid);
            let _ = child.kill();
            let _ = child.wait();
            result.status = RunStatus::TimedOut;
            result.message = format!("{command} did not finish within {} seconds and was stopped.", timeout.as_secs());
        }
    }
    if let Ok(mut set) = running().lock() {
        set.remove(&pid);
    }

    // A process the tool started can keep the pipes open; do not wait for
    // it forever.
    result.stdout = stdout.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    result.stderr = stderr.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    result.duration = started.elapsed();
    result
}

/// Describes a failed run in one line, including the last line of stderr.
pub fn failure_message(run: &NativeRun) -> String {
    let mut message = run.message.clone();
    if let Some(last) = run.stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
        message.push(' ');
        message.push_str(last);
    }
    message
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Each run as the file path followed by the arguments.
    pub type Calls = Arc<Mutex<Vec<Vec<String>>>>;

    /// Tools that find `found` (a name and the paths it resolves to) and
    /// answer every run with `run`, recording the calls.
    pub fn fake_tools(
        found: &[(&str, &[&str])],
        run: impl Fn(&Path, &[&str]) -> NativeRun + Send + Sync + 'static,
    ) -> (Tools, Calls) {
        let found: Vec<(String, Vec<PathBuf>)> =
            found.iter().map(|(name, paths)| (name.to_string(), paths.iter().map(PathBuf::from).collect())).collect();
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let tools = Tools {
            resolve: Some(Box::new(move |name, _extension| {
                found.iter().find(|(n, _)| n == name).map(|(_, paths)| paths.clone()).unwrap_or_default()
            })),
            run: Some(Box::new(move |file, arguments| {
                let mut call = vec![file.to_string_lossy().into_owned()];
                call.extend(arguments.iter().map(|a| a.to_string()));
                recorded.lock().unwrap().push(call);
                run(file, arguments)
            })),
            real: false,
        };
        (tools, calls)
    }

    /// The working directories of the faked runs on this thread so far.
    pub fn working_directories() -> Vec<Option<PathBuf>> {
        WORKING_DIRECTORIES.with(|w| w.borrow().clone())
    }

    /// The calls whose arguments contain `argument`.
    pub fn calls_with(calls: &Calls, argument: &str) -> Vec<Vec<String>> {
        calls.lock().unwrap().iter().filter(|c| c[1..].iter().any(|a| a == argument)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn cmd_exe() -> PathBuf {
        Path::new(&crate::win::system_folder()).join("cmd.exe")
    }

    #[test]
    fn resolves_tools_on_path_only() {
        let cmd = resolve_executable("cmd", ".exe").unwrap();
        assert!(crate::util::eq_ignore_case(&cmd.to_string_lossy(), &cmd_exe().to_string_lossy()));
        assert!(resolve_executable("resik-no-such-tool", ".exe").is_none());
    }

    #[test]
    #[should_panic]
    fn rejects_names_with_paths() {
        resolve_executable(r"..\cmd", ".exe");
    }

    #[test]
    fn batch_arguments() {
        for ok in ["cleanup", "*", "--force", r"C:\x", "a=b,c"] {
            assert!(is_batch_safe_argument(ok), "{ok}");
        }
        for bad in ["", "a b", "a&b", "a|b", "\"x\"", "%PATH%", "a^b", "!x!", "(x)", "<x", ">x"] {
            assert!(!is_batch_safe_argument(bad), "{bad}");
        }
    }

    #[test]
    fn captures_output_and_exit_codes() {
        let ok = run(&cmd_exe(), &["/d", "/c", "echo hello & echo oops 1>&2"], Duration::from_secs(30), None);
        assert_eq!(ok.status, RunStatus::Success);
        assert_eq!(ok.exit_code, Some(0));
        assert_eq!(ok.stdout.trim(), "hello");
        assert_eq!(ok.stderr.trim(), "oops");
        assert_eq!(ok.command, "cmd.exe /d /c echo hello & echo oops 1>&2");

        let failed = run(&cmd_exe(), &["/d", "/c", "echo bad 1>&2 & exit 3"], Duration::from_secs(30), None);
        assert_eq!(failed.status, RunStatus::NonZeroExit);
        assert_eq!(failed.exit_code, Some(3));
        assert_eq!(failure_message(&failed), "cmd.exe /d /c echo bad 1>&2 & exit 3 exited with code 3. bad");
    }

    #[test]
    fn passes_arguments_with_spaces_and_quotes_unchanged() {
        // Through cmd.exe /c the quoting of one argument is visible verbatim.
        let result = run(&cmd_exe(), &["/d", "/c", "echo", "a b"], Duration::from_secs(30), None);
        assert_eq!(result.stdout.trim(), "\"a b\"");
    }

    #[test]
    fn missing_executable_is_not_found() {
        let result = run(Path::new(r"C:\resik-no-such\tool.exe"), &[], Duration::from_secs(1), None);
        assert_eq!(result.status, RunStatus::NotFound);
        assert_eq!(result.message, r"Executable not found: C:\resik-no-such\tool.exe");
        let relative = run(Path::new("cmd.exe"), &[], Duration::from_secs(1), None);
        assert_eq!(relative.status, RunStatus::NotFound);
    }

    #[test]
    fn refuses_unsafe_batch_arguments() {
        let temp = TempDir::new();
        let script = temp.path().join("tool.cmd");
        std::fs::write(&script, "@echo off\r\necho ran\r\n").unwrap();
        let refused = run(&script, &["a & calc"], Duration::from_secs(5), None);
        assert_eq!(refused.status, RunStatus::StartFailed);
        assert_eq!(refused.message, "Refusing to pass 'a & calc' to a batch file, because cmd.exe would re-parse it.");
        let allowed = run(&script, &["cache", "rm", "*"], Duration::from_secs(30), None);
        assert_eq!(allowed.status, RunStatus::Success, "{}", allowed.message);
        assert_eq!(allowed.stdout.trim(), "ran");
    }

    #[test]
    fn stops_the_process_tree_on_timeout() {
        let started = Instant::now();
        // cmd.exe starts ping.exe, which the timeout must also stop.
        let result = run(&cmd_exe(), &["/d", "/c", "ping -n 30 127.0.0.1 >nul"], Duration::from_secs(1), None);
        assert_eq!(result.status, RunStatus::TimedOut);
        assert_eq!(
            result.message,
            "cmd.exe /d /c ping -n 30 127.0.0.1 >nul did not finish within 1 seconds and was stopped."
        );
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn runs_in_the_given_working_directory() {
        let temp = TempDir::new();
        let result = run(&cmd_exe(), &["/d", "/c", "cd"], Duration::from_secs(30), Some(temp.path()));
        assert!(crate::util::eq_ignore_case(result.stdout.trim(), &temp.str()));
    }
}
