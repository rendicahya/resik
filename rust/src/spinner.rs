//! The progress spinner (Spinner.ps1), shown while Resik analyzes targets,
//! measures caches, or waits for a tool.
//!
//! It draws from its own thread, on one console line, with "\r", so it keeps
//! moving while the main thread is blocked. Nothing else may write to the
//! console while it runs: start it after printing, change its text with
//! `set_message`, and let it drop (which clears its line and restores the
//! cursor) before printing again. Ctrl+C also clears it.
//!
//! It is shown only when standard output is a console with a readable width,
//! so redirected output and logs never contain spinner frames. Test builds
//! never draw; `testing::record` captures the messages instead.

use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::win;

// ASCII, like the PowerShell version, for consoles without Unicode symbols.
const FRAMES: [char; 4] = ['|', '/', '-', '\\'];
const FRAME_INTERVAL: Duration = Duration::from_millis(100);

/// Test-ResikSpinnerSupported.
fn supported() -> bool {
    if cfg!(test) || !std::io::stdout().is_terminal() {
        return false;
    }
    win::console_width().is_some_and(|w| w > 10)
}

struct State {
    message: Mutex<String>,
    stop: AtomicBool,
    width: usize,
}

/// One drawn frame: the frame character and message, the seconds the current
/// message has been shown (from one second on), cut and padded to `width`.
fn frame_text(frame: usize, message: &str, elapsed: Duration, width: usize) -> String {
    let mut text = format!("{} {message}", FRAMES[frame % FRAMES.len()]);
    if elapsed.as_secs() >= 1 {
        text.push_str(&format!(" ({}s)", elapsed.as_secs()));
    }
    let mut text: String = text.chars().take(width).collect();
    let length = text.chars().count();
    text.extend(std::iter::repeat_n(' ', width - length));
    text
}

/// Get-ResikSpinnerScript: draws until told to stop, then clears the line.
/// Elapsed time restarts whenever the message changes, so it shows how long
/// the current step has taken.
fn draw(state: &State, out: &mut dyn FnMut(&str)) {
    let mut frame = 0;
    let mut message: Option<String> = None;
    let mut started = Instant::now();
    loop {
        let current = state.message.lock().map(|m| m.clone()).unwrap_or_default();
        if message.as_deref() != Some(current.as_str()) {
            message = Some(current.clone());
            started = Instant::now();
        }
        // `out` checks the stop flag again under the console lock, so a frame
        // is never drawn after Ctrl+C cleared the line.
        if state.stop.load(Ordering::SeqCst) {
            break;
        }
        out(&format!("\r{}", frame_text(frame, &current, started.elapsed(), state.width)));
        frame += 1;
        std::thread::sleep(FRAME_INTERVAL);
    }
    out(&format!("\r{}\r", " ".repeat(state.width)));
}

fn write_console(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

// The running spinner and the cursor visibility to restore (-1: none), for
// the Ctrl+C handler.
fn active() -> &'static Mutex<Option<Arc<State>>> {
    static ACTIVE: OnceLock<Mutex<Option<Arc<State>>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(None))
}
static CURSOR_WAS_VISIBLE: AtomicI32 = AtomicI32::new(-1);

/// Stops the spinner, clears its line, and restores the cursor. Safe to call
/// more than once.
fn stop_active(join: Option<JoinHandle<()>>) {
    let state = active().lock().ok().and_then(|mut a| a.take());
    if let Some(state) = state {
        state.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = join {
            let _ = thread.join();
        } else {
            // Ctrl+C: the drawing thread may never run again.
            write_console(&format!("\r{}\r", " ".repeat(state.width)));
        }
    }
    let visible = CURSOR_WAS_VISIBLE.swap(-1, Ordering::SeqCst);
    if visible >= 0 {
        win::set_console_cursor_visible(visible == 1);
    }
}

unsafe extern "system" fn on_console_control(_event: u32) -> win::Bool {
    stop_active(None);
    // Let the next handler (and finally the default one) end Resik.
    0
}

/// A running spinner, or nothing when the console cannot show one. Dropping
/// it stops it.
pub struct Spinner {
    state: Option<Arc<State>>,
    thread: Option<JoinHandle<()>>,
    #[cfg(test)]
    log: Option<Arc<Mutex<Vec<String>>>>,
}

impl Spinner {
    /// Start-ResikSpinner.
    pub fn start(message: &str) -> Spinner {
        let mut spinner = Spinner {
            state: None,
            thread: None,
            #[cfg(test)]
            log: testing::current(),
        };
        #[cfg(test)]
        spinner.note(format!("start: {message}"));
        if !supported() {
            return spinner;
        }
        let Some(width) = win::console_width() else { return spinner };
        static HANDLER: OnceLock<()> = OnceLock::new();
        HANDLER.get_or_init(|| win::add_control_handler(on_console_control));

        // One column less than the window, so the line never wraps.
        let state = Arc::new(State {
            message: Mutex::new(message.to_string()),
            stop: AtomicBool::new(false),
            width: width - 1,
        });
        if let Ok(mut current) = active().lock() {
            *current = Some(Arc::clone(&state));
        }
        if let Some(visible) = win::console_cursor_visible() {
            CURSOR_WAS_VISIBLE.store(i32::from(visible), Ordering::SeqCst);
            win::set_console_cursor_visible(false);
        }
        let drawn = Arc::clone(&state);
        let thread = std::thread::Builder::new().spawn(move || {
            draw(&drawn, &mut |text| {
                let mut stdout = std::io::stdout().lock();
                // Ctrl+C may have cleared the line since `draw` last looked.
                if drawn.stop.load(Ordering::SeqCst) && !text.ends_with('\r') {
                    return;
                }
                let _ = stdout.write_all(text.as_bytes());
                let _ = stdout.flush();
            });
        });
        match thread {
            Ok(thread) => {
                spinner.state = Some(state);
                spinner.thread = Some(thread);
            }
            // A spinner is a convenience; Resik works the same without one.
            Err(_) => stop_active(None),
        }
        spinner
    }

    /// Set-ResikSpinnerMessage.
    pub fn set_message(&self, message: &str) {
        #[cfg(test)]
        self.note(message.to_string());
        if let Some(state) = &self.state
            && let Ok(mut current) = state.message.lock()
        {
            *current = message.to_string();
        }
    }

    #[cfg(test)]
    fn note(&self, entry: String) {
        if let Some(log) = &self.log {
            log.lock().unwrap().push(entry);
        }
    }
}

impl Drop for Spinner {
    /// Stop-ResikSpinner.
    fn drop(&mut self) {
        #[cfg(test)]
        self.note("stop".to_string());
        if self.state.take().is_some() {
            stop_active(self.thread.take());
        }
    }
}

#[cfg(test)]
pub mod testing {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    thread_local! {
        static RECORDER: RefCell<Option<Arc<Mutex<Vec<String>>>>> = const { RefCell::new(None) };
    }

    pub(super) fn current() -> Option<Arc<Mutex<Vec<String>>>> {
        RECORDER.with(|r| r.borrow().clone())
    }

    /// Runs `body` and returns what spinners started on this thread were told:
    /// "start: <message>", each later message, and "stop".
    pub fn record<R>(body: impl FnOnce() -> R) -> (R, Vec<String>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        RECORDER.with(|r| *r.borrow_mut() = Some(Arc::clone(&log)));
        let result = body();
        RECORDER.with(|r| *r.borrow_mut() = None);
        let entries = log.lock().unwrap().clone();
        (result, entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_not_supported_in_tests() {
        assert!(!supported());
        let spinner = Spinner::start("Working");
        assert!(spinner.state.is_none() && spinner.thread.is_none());
        spinner.set_message("Still working");
    }

    #[test]
    fn frames_are_one_line_wide() {
        assert_eq!(frame_text(0, "Analyzing uv", Duration::ZERO, 20), "| Analyzing uv      ");
        assert_eq!(frame_text(3, "Analyzing uv", Duration::from_millis(2500), 20), "\\ Analyzing uv (2s) ");
        assert_eq!(frame_text(1, "Analyzing a very long name", Duration::ZERO, 10), "/ Analyzin");
        assert_eq!(frame_text(6, "x", Duration::from_secs(61), 12), "- x (61s)   ");
    }

    #[test]
    fn draws_until_told_to_stop() {
        // The same loop as the drawing thread, with output captured.
        let state = Arc::new(State {
            message: Mutex::new("Analyzing uv cache".into()),
            stop: AtomicBool::new(false),
            width: 40,
        });
        let drawn = Arc::new(Mutex::new(String::new()));
        let thread = {
            let state = Arc::clone(&state);
            let drawn = Arc::clone(&drawn);
            std::thread::spawn(move || draw(&state, &mut |text| drawn.lock().unwrap().push_str(text)))
        };
        std::thread::sleep(Duration::from_millis(350));
        *state.message.lock().unwrap() = "Analyzing pip cache".into();
        std::thread::sleep(Duration::from_millis(250));
        state.stop.store(true, Ordering::SeqCst);
        thread.join().unwrap();

        let drawn = drawn.lock().unwrap().clone();
        let starts_with_frame = |message: &str| {
            drawn.split('\r').any(|part| FRAMES.iter().any(|f| part.starts_with(&format!("{f} {message}"))))
        };
        assert!(starts_with_frame("Analyzing uv cache"));
        assert!(starts_with_frame("Analyzing pip cache"));
        // Every frame is exactly one line wide, and the last write clears it.
        assert!(drawn.split('\r').filter(|p| !p.is_empty()).all(|p| p.chars().count() == 40));
        assert!(drawn.ends_with(&format!("\r{}\r", " ".repeat(40))));
    }

    #[test]
    fn records_messages_and_stop() {
        let ((), log) = testing::record(|| {
            let spinner = Spinner::start("Working");
            spinner.set_message("Still working");
        });
        assert_eq!(log, vec!["start: Working", "Still working", "stop"]);
    }
}
