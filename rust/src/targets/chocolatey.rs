//! Chocolatey HTTP cache target (choco), from DeveloperCleanup/Chocolatey.ps1
//! (https://docs.chocolatey.org/en-us/choco/commands/cache/).
//!
//! Uses Chocolatey's own commands, available since Chocolatey CLI 2.1.0 and
//! verified against 2.7.3:
//!   choco cache list            read-only; counts the cached items
//!   choco cache remove --yes    removes the cached items
//! Without administrator rights (Resik never elevates), both act only on the
//! user's HTTP cache. Chocolatey does not report the cache location or size,
//! so Resik shows the item count and cannot measure the space reclaimed.
//! Installed packages and Chocolatey's package metadata are not touched.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};

const NOT_FOUND: &str = "Chocolatey was not found on PATH.";
pub(super) const GROUP: &str = "Chocolatey";

pub struct Chocolatey {
    meta: TargetMeta,
    pub(super) tools: Tools,
}

impl Default for Chocolatey {
    fn default() -> Self {
        Chocolatey {
            meta: TargetMeta::new(
                "choco",
                "Chocolatey HTTP cache",
                Category::Developer,
                Risk::Low,
                "Removes cached package-source responses from your Chocolatey HTTP cache by running \"choco cache \
                 remove\". Installed packages are not touched. The system-wide cache needs administrator rights and \
                 is not cleaned. Chocolatey does not report sizes, so none are shown.",
            )
            .group(GROUP),
            tools: Tools::default(),
        }
    }
}

impl Chocolatey {
    fn executable(&self) -> Option<PathBuf> {
        self.tools.resolve("choco", ".exe")
    }

    /// The "We found ... cached items ..." line from "choco cache list".
    fn cache_summary(&self, choco: &Path) -> Result<String, String> {
        let run = self.tools.run(choco, &["cache", "list"], Duration::from_secs(120));
        if run.status != RunStatus::Success {
            return Err(native::failure_message(&run));
        }
        Ok(run
            .stdout
            .lines()
            .rfind(|line| line.to_lowercase().contains("cached items"))
            .map(|line| line.trim().to_string())
            .unwrap_or_else(|| "Cache size unknown.".to_string()))
    }
}

impl Target for Chocolatey {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.executable() {
            Some(choco) => Detection { available: true, details: choco.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let choco = self.executable().ok_or(NOT_FOUND)?;
        let summary = self.cache_summary(&choco)?;
        Ok(Analysis { estimated_bytes: None, details: format!("User HTTP cache: {summary}") })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let choco = self.executable().ok_or(NOT_FOUND)?;
        let arguments = ["cache", "remove", "--yes"];
        let mut command = MeasuredCommand::new(&choco, &arguments);
        command.timeout = Duration::from_secs(600);
        command.runner = self.tools.runner();
        let mut outcome = command.run();
        if outcome.status == Status::Success {
            let after = self.cache_summary(&choco)?;
            outcome.details.push_str(&format!("; now: {after}"));
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::native::NativeRun;
    use crate::native::testing::{Calls, calls_with, fake_tools};

    const LIST: &str = "Chocolatey v2.7.3\r\nUser HTTP Cache\r\nWe found 1 cached sources.\r\nWe found 23 cached items \
                        for all sources, where 23 items have expired.\r\n";

    fn setup(remove_fails: bool) -> (Chocolatey, Calls) {
        let (tools, calls) =
            fake_tools(&[("choco", &[r"C:\fake\choco.exe"])], move |file, arguments| match arguments {
                ["cache", "list"] => NativeRun::fake(file, arguments, RunStatus::Success, "").with_stdout(LIST),
                ["cache", "remove", ..] if remove_fails => NativeRun::fake(file, arguments, RunStatus::NonZeroExit, ""),
                ["cache", "remove", ..] => NativeRun::fake(file, arguments, RunStatus::Success, ""),
                _ => panic!("unexpected choco call {arguments:?}"),
            });
        (Chocolatey { tools, ..Chocolatey::default() }, calls)
    }

    #[test]
    fn is_not_detected_without_choco() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        let result = analyze_target(&Chocolatey { tools, ..Chocolatey::default() });
        assert_eq!(result.status, Status::Skipped);
        assert!(result.message.starts_with("Not detected:"), "{}", result.message);
    }

    #[test]
    fn reports_the_item_count_without_a_size_estimate() {
        let (target, _calls) = setup(false);
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, None);
        assert_eq!(
            result.message,
            "User HTTP cache: We found 23 cached items for all sources, where 23 items have expired."
        );
    }

    #[test]
    fn runs_choco_cache_remove_yes_and_reports_no_measurements_it_does_not_have() {
        let (target, calls) = setup(false);
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(calls_with(&calls, "remove")[0][1..], ["cache", "remove", "--yes"]);
        assert_eq!(result.measured_bytes, None);
        assert_eq!(result.free_space_change_bytes, None);
        assert!(
            result.message.ends_with("; now: We found 23 cached items for all sources, where 23 items have expired.")
        );
    }

    #[test]
    fn reports_a_failed_removal() {
        let (target, _calls) = setup(true);
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Failed);
    }

    #[test]
    fn says_so_when_choco_prints_no_count() {
        let (tools, _calls) = fake_tools(&[("choco", &[r"C:\fake\choco.exe"])], |file, arguments| {
            NativeRun::fake(file, arguments, RunStatus::Success, "").with_stdout("Chocolatey v2.7.3\r\n")
        });
        assert_eq!(
            analyze_target(&Chocolatey { tools, ..Chocolatey::default() }).message,
            "User HTTP cache: Cache size unknown."
        );
    }
}
