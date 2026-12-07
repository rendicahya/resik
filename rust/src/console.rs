//! The console: output, prompts, and what the terminal supports. `Host`
//! abstracts it so the CLI can be tested without a console.

use std::io::{BufRead, IsTerminal, Write};

use crate::picker::{ConsoleScreen, PickerAction, PickerMode, PickerState};
use crate::win::DriveSpace;

/// The answer to "Clean these targets?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupAnswer {
    Yes,
    /// Yes, and yes to every later question about a folder or version.
    All,
    No,
}

/// "y"/"yes" is Yes, "a"/"all" is All, anything else (including no answer)
/// is No.
pub fn parse_cleanup_answer(answer: Option<&str>) -> CleanupAnswer {
    match answer.map(|a| a.trim().to_lowercase()).as_deref() {
        Some("y" | "yes") => CleanupAnswer::Yes,
        Some("a" | "all") => CleanupAnswer::All,
        _ => CleanupAnswer::No,
    }
}

/// Only "y" or "yes" confirms.
pub fn parse_confirmation(answer: Option<&str>) -> bool {
    matches!(answer.map(|a| a.trim().to_lowercase()).as_deref(), Some("y" | "yes"))
}

/// Asks a yes/no question on the console, like Read-ResikConfirmation; only
/// "y" or "yes" confirms. Targets call it from `clean` only when their
/// context has `can_prompt`.
pub fn confirm(prompt: &str) -> bool {
    parse_confirmation(ConsoleHost.read_line(prompt).as_deref())
}

pub trait Host {
    fn write_line(&mut self, line: &str);
    /// Writes "resik: <message>" to standard error.
    fn write_error(&mut self, message: &str);
    /// True when a person can answer a prompt on the console.
    fn interactive_input(&self) -> bool;
    /// The width reports are fitted to, or 0 (no limit) when output goes to
    /// a file or pipe, so logs keep every detail.
    fn report_width(&self) -> usize;
    /// Shows `prompt` and reads one line; `None` at end of input.
    fn read_line(&mut self, prompt: &str) -> Option<String>;
    fn drive_space(&self) -> Vec<DriveSpace>;
    /// How the user can pick targets.
    fn picker_mode(&self) -> PickerMode;
    /// Runs the full picker; the selection is left in `state`.
    fn show_picker(&mut self, state: &mut PickerState<'_>, title: &str) -> PickerAction;
}

/// The real console.
pub struct ConsoleHost;

impl Host for ConsoleHost {
    fn write_line(&mut self, line: &str) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
    }

    fn write_error(&mut self, message: &str) {
        let _ = writeln!(std::io::stderr().lock(), "resik: {message}");
    }

    fn interactive_input(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn report_width(&self) -> usize {
        if !std::io::stdout().is_terminal() {
            return 0;
        }
        crate::win::console_width().map(|w| w.max(20)).unwrap_or(80)
    }

    fn read_line(&mut self, prompt: &str) -> Option<String> {
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "{prompt}: ");
        let _ = out.flush();
        drop(out);
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }
    }

    fn drive_space(&self) -> Vec<DriveSpace> {
        crate::win::drive_space()
    }

    /// `None` when input is redirected, `Numbered` when output is redirected
    /// or input is not a console (a terminal that passes keys through a pipe),
    /// otherwise `Keys`.
    fn picker_mode(&self) -> PickerMode {
        if !std::io::stdin().is_terminal() {
            return PickerMode::None;
        }
        if !std::io::stdout().is_terminal()
            || crate::win::console_input_mode().is_none()
            || crate::win::console_width().is_none()
        {
            return PickerMode::Numbered;
        }
        PickerMode::Keys
    }

    fn show_picker(&mut self, state: &mut PickerState<'_>, title: &str) -> PickerAction {
        let mut screen = ConsoleScreen::open();
        crate::picker::show(state, title, &mut screen)
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::picker::testing::FakeScreen;

    /// A host that records output and answers prompts from a list.
    #[derive(Default)]
    pub struct TestHost {
        pub out: Vec<String>,
        pub err: Vec<String>,
        pub interactive: bool,
        pub width: usize,
        pub answers: Vec<String>,
        pub prompts: Vec<String>,
        pub drives: Vec<DriveSpace>,
        pub picker_mode: PickerMode,
        /// The console the full picker draws on.
        pub screen: FakeScreen,
    }

    impl TestHost {
        pub fn interactive(answers: &[&str]) -> Self {
            TestHost {
                interactive: true,
                answers: answers.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            }
        }

        pub fn text(&self) -> String {
            self.out.join("\n")
        }
    }

    impl Host for TestHost {
        fn write_line(&mut self, line: &str) {
            self.out.push(line.to_string());
        }
        fn write_error(&mut self, message: &str) {
            self.err.push(format!("resik: {message}"));
        }
        fn interactive_input(&self) -> bool {
            self.interactive
        }
        fn report_width(&self) -> usize {
            self.width
        }
        fn read_line(&mut self, prompt: &str) -> Option<String> {
            self.prompts.push(prompt.to_string());
            if self.answers.is_empty() { None } else { Some(self.answers.remove(0)) }
        }
        fn drive_space(&self) -> Vec<DriveSpace> {
            self.drives.clone()
        }
        fn picker_mode(&self) -> PickerMode {
            self.picker_mode
        }
        fn show_picker(&mut self, state: &mut PickerState<'_>, title: &str) -> PickerAction {
            crate::picker::show(state, title, &mut self.screen)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_answers() {
        assert_eq!(parse_cleanup_answer(Some(" Y ")), CleanupAnswer::Yes);
        assert_eq!(parse_cleanup_answer(Some("yes")), CleanupAnswer::Yes);
        assert_eq!(parse_cleanup_answer(Some("A")), CleanupAnswer::All);
        assert_eq!(parse_cleanup_answer(Some("all")), CleanupAnswer::All);
        assert_eq!(parse_cleanup_answer(Some("")), CleanupAnswer::No);
        assert_eq!(parse_cleanup_answer(Some("n")), CleanupAnswer::No);
        assert_eq!(parse_cleanup_answer(None), CleanupAnswer::No);
    }

    #[test]
    fn confirmations() {
        assert!(parse_confirmation(Some("y")));
        assert!(parse_confirmation(Some("YES")));
        assert!(!parse_confirmation(Some("a")));
        assert!(!parse_confirmation(None));
    }
}
