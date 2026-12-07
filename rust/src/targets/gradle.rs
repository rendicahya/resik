//! Gradle user home target (gradle, analysis only), from
//! DeveloperCleanup/Gradle.ps1
//! (https://docs.gradle.org/current/userguide/directory_layout.html).
//!
//! Gradle has no command that cleans its caches, and its documentation does
//! not describe deleting them by hand as safe. It cleans them itself: version
//! caches unused for 30 days, unused wrapper distributions, and daemon logs
//! older than 14 days are removed when a daemon stops. Resik therefore only
//! reports how much space the Gradle user home uses, and never deletes it.
//!
//! The Gradle user home is GRADLE_USER_HOME, else %USERPROFILE%\.gradle.

use std::path::Path;

use super::Env;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::report::format_size_u64;

pub struct Gradle {
    meta: TargetMeta,
    pub(super) env: Env,
}

impl Default for Gradle {
    fn default() -> Self {
        Gradle {
            meta: TargetMeta::new(
                "gradle",
                "Gradle caches",
                Category::Developer,
                Risk::Low,
                "Analysis only: reports the size of the Gradle caches, wrapper distributions, and daemon logs. Gradle \
                 has no command to clean them and removes unused entries itself, so Resik does not delete anything \
                 here.",
            ),
            env: Env::default(),
        }
    }
}

impl Gradle {
    fn user_home(&self) -> Result<String, String> {
        let configured = self.env.var("GRADLE_USER_HOME").unwrap_or_else(|| {
            let profile = self.env.var("USERPROFILE").unwrap_or_else(crate::win::user_profile);
            super::join(&profile, ".gradle")
        });
        let path = filesystem::expand_configured_path(&configured).trim_end_matches('\\').to_string();
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Not measuring the Gradle user home: {issue}"));
        }
        Ok(crate::util::full_path(&path).unwrap_or(path))
    }
}

impl Target for Gradle {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let home = self.user_home()?;
        if !Path::new(&home).is_dir() {
            return Ok(Detection::missing(&format!("No Gradle user home at {home}")));
        }
        Ok(Detection { available: true, details: home })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let home = self.user_home()?;
        let (mut bytes, mut unreadable) = (0u64, 0u64);
        let mut parts = Vec::new();
        for name in ["caches", r"wrapper\dists", "daemon"] {
            let path = super::join(&home, name);
            if !Path::new(&path).is_dir() {
                continue;
            }
            let size = filesystem::measure_directory(Path::new(&path));
            bytes += size.bytes;
            unreadable += size.unreadable;
            parts.push(format!("{name} {}", format_size_u64(Some(size.bytes))));
        }
        let listed = if parts.is_empty() { "no caches".to_string() } else { parts.join(", ") };
        let mut details = format!("{home} ({listed}). Gradle removes unused entries itself; Resik does not clean it.");
        if unreadable > 0 {
            details.push_str(&format!(" {unreadable} folder(s) could not be read."));
        }
        Ok(Analysis { estimated_bytes: Some(bytes), details })
    }

    fn can_clean(&self) -> bool {
        false
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        Err("gradle is analysis only.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::TempDir;

    fn setup() -> (TempDir, Gradle) {
        let home = TempDir::new();
        home.file(r"caches\modules-2\a.jar", 3000);
        home.file(r"wrapper\dists\gradle-8.10-bin\x.zip", 2000);
        home.file(r"daemon\8.10\daemon.log", 100);
        home.file("gradle.properties", 50);
        let target = Gradle { env: Env::fake(&[("GRADLE_USER_HOME", &home.str())]), ..Gradle::default() };
        (home, target)
    }

    #[test]
    fn defaults_to_the_user_profile_gradle_folder() {
        let profile = TempDir::new();
        let target = Gradle { env: Env::fake(&[("USERPROFILE", &profile.str())]), ..Gradle::default() };
        assert_eq!(target.user_home().unwrap(), format!(r"{}\.gradle", profile.str()));
    }

    #[test]
    fn is_not_detected_without_a_gradle_user_home() {
        let (home, _) = setup();
        let missing = home.path().join("missing-gradle").to_string_lossy().into_owned();
        let target = Gradle { env: Env::fake(&[("GRADLE_USER_HOME", &missing)]), ..Gradle::default() };
        assert_eq!(analyze_target(&target).status, Status::Skipped);
    }

    #[test]
    fn reports_caches_wrapper_distributions_and_daemon_logs_but_not_settings() {
        let (home, target) = setup();
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(5100));
        assert_eq!(
            result.message,
            format!(
                r"{} (caches 2.9 KB, wrapper\dists 2.0 KB, daemon 100 B). Gradle removes unused entries itself; Resik does not clean it.",
                home.str()
            )
        );
    }

    #[test]
    fn does_not_measure_a_protected_location() {
        let target =
            Gradle { env: Env::fake(&[("GRADLE_USER_HOME", &crate::win::user_profile())]), ..Gradle::default() };
        assert!(analyze_target(&target).message.contains("Not measuring the Gradle user home"));
    }

    #[test]
    fn is_never_cleaned() {
        let (_home, target) = setup();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Unsupported);
    }
}
