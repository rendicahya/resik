//! Shared target and result models.
//!
//! Sizes use `None` to mean "not measured", which is deliberately distinct
//! from zero.

use std::fmt;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Windows,
    Apps,
    Developer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Low,
    Medium,
    High,
}

impl fmt::Display for Risk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Risk::Low => "Low",
            Risk::Medium => "Medium",
            Risk::High => "High",
        })
    }
}

/// The complete set of result statuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Success,
    PartialSuccess,
    Failed,
    Skipped,
    AnalysisOnly,
    Unsupported,
    // Part of the documented status set; like the PowerShell version, no
    // target returns it yet.
    #[allow(dead_code)]
    Unknown,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Success => "Success",
            Status::PartialSuccess => "PartialSuccess",
            Status::Failed => "Failed",
            Status::Skipped => "Skipped",
            Status::AnalysisOnly => "AnalysisOnly",
            Status::Unsupported => "Unsupported",
            Status::Unknown => "Unknown",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Analyze,
    Clean,
}

/// What every target describes about itself.
#[derive(Clone, Debug)]
pub struct TargetMeta {
    /// Lowercase letters, digits, and hyphens, starting with a letter or digit.
    pub id: String,
    pub name: String,
    // Required target metadata; like the PowerShell version, nothing reads it
    // outside the tests yet.
    #[allow(dead_code)]
    pub category: Category,
    pub risk: Risk,
    pub description: String,
    /// Never selected by `--all` or by "select all" in the picker; must be
    /// chosen by ID or one by one.
    pub explicit_only: bool,
    /// Targets with the same group (such as the parts of one browser) are
    /// shown together under that heading in the picker.
    pub group: String,
    /// Listed first in its section of the report and the picker (for
    /// `windows-update`, which often frees the most space but cannot
    /// estimate it).
    pub list_first: bool,
}

impl TargetMeta {
    pub fn new(id: &str, name: &str, category: Category, risk: Risk, description: &str) -> Self {
        assert!(is_valid_target_id(id), "invalid target ID '{id}'");
        assert!(!name.is_empty() && !description.is_empty());
        TargetMeta {
            id: id.to_string(),
            name: name.to_string(),
            category,
            risk,
            description: description.to_string(),
            explicit_only: false,
            group: String::new(),
            list_first: false,
        }
    }

    pub fn explicit_only(mut self) -> Self {
        self.explicit_only = true;
        self
    }

    pub fn group(mut self, group: &str) -> Self {
        self.group = group.to_string();
        self
    }

    pub fn list_first(mut self) -> Self {
        self.list_first = true;
        self
    }
}

/// True for `^[a-z0-9][a-z0-9-]*$`.
pub fn is_valid_target_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[derive(Clone, Debug, Default)]
pub struct Detection {
    pub available: bool,
    pub details: String,
}

impl Detection {
    pub fn found() -> Self {
        Detection { available: true, details: String::new() }
    }

    pub fn missing(details: &str) -> Self {
        Detection { available: false, details: details.to_string() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    /// `None` when the size cannot be measured.
    pub estimated_bytes: Option<u64>,
    pub details: String,
}

/// What a target's `clean` receives.
#[derive(Clone, Copy, Debug, Default)]
pub struct CleanContext {
    /// A person can answer questions on the console.
    pub can_prompt: bool,
    /// That person answered "a" (yes to all) at the cleanup prompt, so the
    /// target asks nothing more. Never set by `--force`.
    pub accept_all: bool,
}

/// What a target's `clean` returns. Missing measurements are `None`.
#[derive(Clone, Debug)]
pub struct CleanOutcome {
    /// Success, PartialSuccess, Failed, or Skipped.
    pub status: Status,
    pub details: String,
    /// Observed reduction of the target's cache contents.
    pub measured_bytes: Option<i64>,
    /// Observed change in free disk space; other activity can affect it.
    pub free_space_change_bytes: Option<i64>,
}

impl CleanOutcome {
    /// Nothing was there to clean; nothing was measured.
    pub fn skipped(details: &str) -> Self {
        CleanOutcome {
            status: Status::Skipped,
            details: details.to_string(),
            measured_bytes: None,
            free_space_change_bytes: None,
        }
    }
}

/// A cleanup target.
///
/// `detect` and `analyze` must not modify anything on disk; they may run on
/// several threads at once and must not write to the console. A target whose
/// `can_clean` is false is analysis-only. `clean` must re-resolve and
/// re-validate what it removes rather than trust the earlier analysis.
pub trait Target: Send + Sync {
    fn meta(&self) -> &TargetMeta;
    fn detect(&self) -> Result<Detection, String>;
    fn analyze(&self) -> Result<Analysis, String>;
    fn can_clean(&self) -> bool {
        false
    }
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        Err("This target supports analysis only.".to_string())
    }
}

/// The result of analyzing or cleaning one target.
#[derive(Clone, Debug)]
pub struct TargetResult {
    pub target_id: String,
    pub operation: Operation,
    pub status: Status,
    pub message: String,
    pub estimated_bytes: Option<u64>,
    pub measured_bytes: Option<i64>,
    pub free_space_change_bytes: Option<i64>,
    pub duration: Option<Duration>,
}

impl TargetResult {
    pub fn new(target_id: &str, operation: Operation, status: Status, message: &str) -> Self {
        TargetResult {
            target_id: target_id.to_string(),
            operation,
            status,
            message: message.to_string(),
            estimated_bytes: None,
            measured_bytes: None,
            free_space_change_bytes: None,
            duration: None,
        }
    }
}

#[cfg(test)]
pub mod testing {
    //! A configurable fake target for tests.

    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type DetectFn = Box<dyn Fn() -> Result<Detection, String> + Send + Sync>;
    type AnalyzeFn = Box<dyn Fn() -> Result<Analysis, String> + Send + Sync>;
    type CleanFn = Box<dyn Fn(&CleanContext) -> Result<CleanOutcome, String> + Send + Sync>;

    pub struct FakeTarget {
        pub meta: TargetMeta,
        pub detect: DetectFn,
        pub analyze: AnalyzeFn,
        pub clean: Option<CleanFn>,
        pub clean_calls: AtomicUsize,
        pub last_context: Mutex<Option<CleanContext>>,
    }

    impl FakeTarget {
        /// A detected target estimating `bytes`, cleaned successfully.
        pub fn new(id: &str, bytes: Option<u64>) -> Self {
            FakeTarget {
                meta: TargetMeta::new(id, &format!("Fake {id}"), Category::Developer, Risk::Low, "Fake target."),
                detect: Box::new(|| Ok(Detection::found())),
                analyze: Box::new(move || Ok(Analysis { estimated_bytes: bytes, details: String::new() })),
                clean: Some(Box::new(|_| {
                    Ok(CleanOutcome {
                        status: Status::Success,
                        details: "Cleaned.".to_string(),
                        measured_bytes: Some(10),
                        free_space_change_bytes: Some(12),
                    })
                })),
                clean_calls: AtomicUsize::new(0),
                last_context: Mutex::new(None),
            }
        }

        pub fn analysis_only(mut self) -> Self {
            self.clean = None;
            self
        }

        pub fn with_meta(mut self, change: impl FnOnce(TargetMeta) -> TargetMeta) -> Self {
            self.meta = change(self.meta);
            self
        }

        pub fn with_detect(mut self, f: impl Fn() -> Result<Detection, String> + Send + Sync + 'static) -> Self {
            self.detect = Box::new(f);
            self
        }

        pub fn with_analyze(mut self, f: impl Fn() -> Result<Analysis, String> + Send + Sync + 'static) -> Self {
            self.analyze = Box::new(f);
            self
        }

        pub fn with_clean(
            mut self,
            f: impl Fn(&CleanContext) -> Result<CleanOutcome, String> + Send + Sync + 'static,
        ) -> Self {
            self.clean = Some(Box::new(f));
            self
        }

        pub fn calls(&self) -> usize {
            self.clean_calls.load(Ordering::SeqCst)
        }
    }

    impl Target for FakeTarget {
        fn meta(&self) -> &TargetMeta {
            &self.meta
        }
        fn detect(&self) -> Result<Detection, String> {
            (self.detect)()
        }
        fn analyze(&self) -> Result<Analysis, String> {
            (self.analyze)()
        }
        fn can_clean(&self) -> bool {
            self.clean.is_some()
        }
        fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
            self.clean_calls.fetch_add(1, Ordering::SeqCst);
            *self.last_context.lock().unwrap() = Some(*context);
            match &self.clean {
                Some(f) => f(context),
                None => Err("This target supports analysis only.".to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_ids() {
        assert!(is_valid_target_id("uv"));
        assert!(is_valid_target_id("scoop-cache"));
        assert!(is_valid_target_id("7zip"));
        assert!(!is_valid_target_id("-uv"));
        assert!(!is_valid_target_id("Uv"));
        assert!(!is_valid_target_id(""));
        assert!(!is_valid_target_id("u_v"));
    }

    #[test]
    #[should_panic]
    fn meta_rejects_invalid_id() {
        TargetMeta::new("Bad", "Bad", Category::Windows, Risk::Low, "x");
    }
}
