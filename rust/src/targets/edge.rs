//! Microsoft Edge reset (edge-profile), from WindowsCleanup/Edge.ps1. Edge's
//! caches are cleaned by the edge-cache, edge-code-cache, edge-gpu-cache, and
//! edge-service-workers targets (chromium.rs), which use `user_data_path`.
//!
//! edge-profile (High, explicit-only) deletes the whole
//! %LOCALAPPDATA%\Microsoft\Edge\User Data folder (Edge stable; Beta, Dev, and
//! Canary are not touched), which resets Edge as if it had just been
//! installed: every profile with its history, cookies, saved passwords,
//! extensions, and settings. It asks first, like scoop-persist, and --force
//! never answers that question. Edge keeps these files open (Startup boost can
//! keep it running with no window), so it then asks to close Edge
//! (process.rs). Data that Edge sync has stored in a Microsoft account comes
//! back after signing in again. Microsoft Edge WebView2, which Windows and
//! other apps use, keeps its data in the apps' own folders and runs as
//! msedgewebview2.exe, so it is not affected.

use std::path::{Path, PathBuf};

use super::chromium;
use crate::deletion;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::process::{self, AppControl, AppSpec};
use crate::report::format_size_u64;

/// %LOCALAPPDATA%\Microsoft\Edge, the scope edge-profile deletes inside.
pub fn edge_root(local_app_data: &str) -> String {
    super::join(local_app_data, r"Microsoft\Edge")
}

pub fn user_data_path(local_app_data: &str) -> String {
    super::join(&edge_root(local_app_data), "User Data")
}

pub struct EdgeProfile {
    meta: TargetMeta,
    /// %LOCALAPPDATA%, unless a test points it elsewhere.
    pub(super) local_app_data: Option<String>,
    pub(super) apps: AppControl,
}

impl Default for EdgeProfile {
    fn default() -> Self {
        EdgeProfile {
            meta: TargetMeta::new(
                "edge-profile",
                "Microsoft Edge data (reset)",
                Category::Windows,
                Risk::High,
                "Deletes all Microsoft Edge data in %LOCALAPPDATA%\\Microsoft\\Edge\\User Data: every profile with \
                 its history, cookies, saved passwords, extensions, and settings, so Edge starts as if newly \
                 installed. Only data synced to a Microsoft account comes back. It cannot be recovered, so Resik asks \
                 first, and asks to close Edge if it is running. Never chosen by --all or \"select all\".",
            )
            .explicit_only()
            .group("Microsoft Edge"),
            local_app_data: None,
            apps: AppControl::default(),
        }
    }
}

impl EdgeProfile {
    fn local(&self) -> String {
        self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data)
    }

    fn app(&self) -> AppSpec {
        chromium::spec("edge", &self.local(), "").app
    }

    /// The User Data folder after the safety checks.
    fn checked_user_data(&self) -> Result<String, String> {
        let local = self.local();
        let user_data = user_data_path(&local);
        if let Some(issue) = filesystem::safety_issue(&user_data) {
            return Err(format!("Refusing to clean Microsoft Edge data: {issue}"));
        }
        if Path::new(&user_data).exists() && !filesystem::is_real_folder(&user_data, &edge_root(&local)) {
            return Err(format!("Refusing to clean Microsoft Edge data: {user_data} is a link."));
        }
        Ok(user_data)
    }
}

/// The number of profiles (folders with a Preferences file) in `user_data`.
fn profile_count(user_data: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(user_data) else { return 0 };
    entries.flatten().filter(|e| e.path().is_dir() && e.path().join("Preferences").is_file()).count()
}

impl Target for EdgeProfile {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let user_data = user_data_path(&self.local());
        if !Path::new(&user_data).is_dir() {
            return Ok(Detection::missing(&format!("No Microsoft Edge data at {user_data}.")));
        }
        Ok(Detection { available: true, details: user_data })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let user_data = self.checked_user_data()?;
        let size = filesystem::measure_path_set(&[PathBuf::from(&user_data)]);
        let mut details = format!(
            "{user_data} ({} files, {} profile(s)): history, cookies, saved passwords, extensions, and settings",
            size.files,
            profile_count(&user_data)
        );
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        let app = self.app();
        if self.apps.is_running(&app) {
            details.push_str(&format!(". {}", process::running_note(&app)));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Deletes the whole User Data folder, only after the user confirms it.
    /// --force does not answer this question.
    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        if !context.can_prompt {
            return Ok(CleanOutcome::skipped(
                "Microsoft Edge data is removed only after you confirm it, which needs a terminal. Nothing was \
                 removed.",
            ));
        }
        let root = edge_root(&self.local());
        let user_data = self.checked_user_data()?;
        if !Path::new(&user_data).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No Microsoft Edge data at {user_data}; nothing to clean.")));
        }

        let paths = [PathBuf::from(&user_data)];
        let before = filesystem::measure_path_set(&paths);
        let what = format!(
            "all Microsoft Edge data ({}) in {user_data}, including history, cookies, saved passwords, extensions, \
             and settings of every profile",
            format_size_u64(Some(before.bytes))
        );
        if context.accept_all {
            println!("Deleting {what} (you answered yes to all).");
        } else if !self.apps.ask(&format!("Delete {what}? It cannot be recovered. [y/N]")) {
            return Ok(CleanOutcome::skipped("You kept the Microsoft Edge data. Nothing was removed."));
        }
        // Asked after the deletion question, so Edge is closed only when the
        // data is really going to be deleted.
        if let Some(refusal) = self.apps.close_for_cleanup(
            context,
            &self.app(),
            "its data",
            "Open tabs are closed without asking, and downloads in progress stop.",
        ) {
            return Ok(refusal);
        }

        let free_before = crate::win::free_space(&root);
        let errors = match deletion::remove_directory_tree(&user_data, &root, &filesystem::protected_paths()) {
            Ok(removal) => removal.errors,
            Err(error) => vec![error],
        };
        let after = filesystem::measure_path_set(&paths);
        let free_after = crate::win::free_space(&root);

        let measured =
            (before.unreadable == 0 && after.unreadable == 0).then(|| before.bytes as i64 - after.bytes as i64);
        let (status, details) = if errors.is_empty() {
            (Status::Success, format!("Deleted {user_data}. Edge starts as if newly installed."))
        } else {
            (
                if measured.is_some_and(|m| m > 0) { Status::PartialSuccess } else { Status::Failed },
                format!(
                    "{} item(s) in {user_data} could not be deleted, for example {}. Close Microsoft Edge, then try \
                     again.",
                    errors.len(),
                    errors[0]
                ),
            )
        };
        Ok(CleanOutcome {
            status,
            details,
            measured_bytes: measured,
            free_space_change_bytes: match (free_before, free_after) {
                (Some(b), Some(a)) => Some(a as i64 - b as i64),
                _ => None,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::catalog;
    use crate::cleanup::clean_target;
    use crate::process::testing::FakeApps;
    use crate::test_support::{TempDir, junction};

    fn prompting(accept_all: bool) -> CleanContext {
        CleanContext { can_prompt: true, accept_all }
    }

    /// Edge's User Data with two profiles; "Not a profile" has no
    /// Preferences file.
    fn setup() -> (TempDir, FakeApps, EdgeProfile) {
        let local = TempDir::new();
        for (file, size) in [
            (r"Default\Preferences", 10),
            (r"Default\Cache\Cache_Data\data_1", 1000),
            (r"Default\Code Cache\js\index", 200),
            (r"Default\History", 50),
            (r"Default\Network\Cookies", 60),
            (r"Default\Service Worker\CacheStorage\x", 70),
            (r"Profile 1\Preferences", 10),
            (r"Profile 1\GPUCache\data_0", 300),
            (r"Not a profile\Cache\x", 4000),
            (r"GrShaderCache\data_0", 400),
            ("Local State", 20),
        ] {
            local.file(&format!(r"Microsoft\Edge\User Data\{file}"), size);
        }
        let apps = FakeApps::new();
        let target = EdgeProfile { local_app_data: Some(local.str()), apps: apps.control(), ..EdgeProfile::default() };
        (local, apps, target)
    }

    fn history(local: &TempDir) -> PathBuf {
        local.path().join(r"Microsoft\Edge\User Data\Default\History")
    }

    #[test]
    fn registers_edge_profile_as_high_risk_and_explicit_only_and_the_cache_parts_as_edge_targets() {
        let catalog = catalog::targets();
        let find = |id: &str| catalog.iter().find(|t| t.meta().id == id).map(|t| t.meta().clone()).unwrap();
        let reset = find("edge-profile");
        assert_eq!(reset.risk, Risk::High);
        assert!(reset.explicit_only);
        for id in ["edge-cache", "edge-code-cache", "edge-gpu-cache", "edge-service-workers"] {
            let meta = find(id);
            assert_eq!(meta.category, Category::Windows);
            assert_eq!(meta.group, "Microsoft Edge");
        }
    }

    #[test]
    fn is_not_detected_without_edge_data() {
        let local = TempDir::new();
        let target = EdgeProfile { local_app_data: Some(local.str()), ..EdgeProfile::default() };
        assert!(analyze_target(&target).message.starts_with("Not detected: "));
    }

    #[test]
    fn says_it_will_ask_to_close_edge_while_it_runs() {
        let (_local, apps, target) = setup();
        apps.set_open(true);
        let result = analyze_target(&target);
        assert!(result.message.ends_with("Microsoft Edge is running; Resik will ask to close it before cleaning"));
        assert!(result.message.contains("2 profile(s)"), "{}", result.message);
    }

    #[test]
    fn deletes_the_whole_user_data_folder_after_confirmation() {
        let (local, apps, target) = setup();
        let result = clean_target(&target, None, prompting(false));
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(6120));
        assert!(!local.path().join(r"Microsoft\Edge\User Data").exists());
        assert!(local.path().join(r"Microsoft\Edge").is_dir());
        assert_eq!(apps.prompts().len(), 1);
        assert!(apps.prompts()[0].starts_with("Delete all Microsoft Edge data (6.0 KB) in "), "{}", apps.prompts()[0]);
    }

    #[test]
    fn keeps_the_data_when_the_question_is_declined() {
        let (local, apps, target) = setup();
        apps.answer_all(false);
        assert_eq!(clean_target(&target, None, prompting(false)).status, Status::Skipped);
        assert!(history(&local).exists());
    }

    #[test]
    fn does_not_ask_after_accept_all() {
        let (_local, apps, target) = setup();
        assert_eq!(clean_target(&target, None, prompting(true)).status, Status::Success);
        assert!(apps.prompts().is_empty());
    }

    #[test]
    fn removes_nothing_without_a_terminal() {
        let (local, apps, target) = setup();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
        assert!(history(&local).exists());
        assert!(apps.prompts().is_empty());
    }

    #[test]
    fn asks_to_delete_first_then_to_close_edge_and_resets_it() {
        let (local, apps, target) = setup();
        apps.set_open(true);
        let result = clean_target(&target, None, prompting(false));
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert!(!local.path().join(r"Microsoft\Edge\User Data").exists());
        let prompts = apps.prompts();
        assert_eq!(prompts.len(), 2);
        assert!(prompts[0].starts_with("Delete all Microsoft Edge data"));
        assert!(prompts[1].starts_with("Microsoft Edge is running, so its data cannot be deleted."));
        assert_eq!(apps.stops(), ["msedge"]);
    }

    #[test]
    fn does_not_close_edge_when_the_reset_is_declined() {
        let (local, apps, target) = setup();
        apps.set_open(true);
        apps.answer_all(false);
        let result = clean_target(&target, None, prompting(false));
        assert_eq!(result.message, "You kept the Microsoft Edge data. Nothing was removed.");
        assert_eq!(apps.prompts().len(), 1);
        assert!(apps.stops().is_empty());
        assert!(history(&local).exists());
    }

    #[test]
    fn asks_to_close_edge_after_accept_all_and_keeps_the_data_when_declined() {
        let (local, apps, target) = setup();
        apps.set_open(true);
        apps.answer("Microsoft Edge is running", false);
        let result = clean_target(&target, None, prompting(true));
        assert_eq!(result.status, Status::Skipped);
        assert_eq!(result.message, "You kept Microsoft Edge open. Nothing was removed.");
        assert!(history(&local).exists());
    }

    #[test]
    fn refuses_a_user_data_folder_that_is_a_junction() {
        let local = TempDir::new();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file(r"Default\History", 50);
        local.dir(r"Microsoft\Edge");
        junction(&local.path().join(r"Microsoft\Edge\User Data"), elsewhere.path());
        let apps = FakeApps::new();
        let target = EdgeProfile { local_app_data: Some(local.str()), apps: apps.control(), ..EdgeProfile::default() };
        let result = clean_target(&target, None, prompting(true));
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean Microsoft Edge data"), "{}", result.message);
        assert!(precious.exists());
    }
}
