//! JetBrains IDE targets (jetbrains, jetbrains-leftovers), from
//! DeveloperCleanup/JetBrains.ps1
//! (https://www.jetbrains.com/help/idea/directories-used-by-the-ide-to-store-settings-caches-plugins-and-logs.html).
//!
//! Each IDE version keeps a system folder, %LOCALAPPDATA%\JetBrains\
//! <product><version>, holding caches, indexes, logs, plugins, and Local
//! History, and a config folder, %APPDATA%\JetBrains\<product><version>, holding
//! settings and plugins. The IDEs have no command-line cleanup. Their own tools
//! are File | Invalidate Caches (for the running IDE) and Help | Delete Leftover
//! IDE Directories (for old versions), and a new major version removes the
//! caches and logs of versions unused for 180 days.
//!
//!   jetbrains            (analysis only) reports the size of the caches and
//!                        index folders of every version. Deleting them under a
//!                        running IDE can corrupt them, and Local History next
//!                        to them must be kept, so Resik never deletes them.
//!   jetbrains-leftovers  deletes both folders of an IDE version, typically one
//!                        that is no longer installed, with
//!                        `remove_directory_tree`. Resik cannot reliably tell
//!                        whether a version is installed (portable and Toolbox
//!                        installs leave no record), so it asks about every
//!                        version, and asks to close a running JetBrains IDE first.
//!                        This also deletes the version's settings and Local
//!                        History, so it is High risk and explicit only.
//!
//! Only the default locations are checked: IDEs moved with idea.system.path or
//! idea.config.path, and Android Studio (under %LOCALAPPDATA%\Google), are not
//! detected. A running IDE is recognized by its launcher's process name.

use std::path::{Path, PathBuf};

use super::app_cache;
use crate::deletion;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::process::{AppControl, AppSpec};
use crate::report::format_size_u64;
use crate::util::eq_ignore_case;
use crate::win;

/// The launchers' names (idea64.exe, pycharm64.exe, ...) without "64" and
/// ".exe". The Toolbox app is not an IDE.
const IDE_LAUNCHERS: [&str; 17] = [
    "idea",
    "pycharm",
    "webstorm",
    "phpstorm",
    "clion",
    "goland",
    "rider",
    "datagrip",
    "rubymine",
    "dataspell",
    "rustrover",
    "aqua",
    "writerside",
    "appcode",
    "mps",
    "gateway",
    "jetbrains_client",
];

pub type RunningIdesFn = dyn Fn() -> Vec<String> + Send + Sync;

/// %LOCALAPPDATA%\JetBrains.
fn default_system_root() -> String {
    super::join(&filesystem::local_app_data(), "JetBrains")
}

/// The folders directly in `root` that are not links, sorted by name.
fn real_subfolders(root: &str) -> Vec<(String, String)> {
    app_cache::subfolders(root)
        .into_iter()
        .filter(|path| std::fs::symlink_metadata(path).is_ok_and(|m| !filesystem::is_reparse(&m)))
        .map(|path| (Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), path))
        .collect()
}

/// Adds `bytes` to the entry for `key` (compared without case, like
/// PowerShell's ordered dictionary), keeping first-seen order.
fn add_to<T>(entries: &mut Vec<(String, T)>, key: &str, value: T, merge: impl FnOnce(&mut T, T)) {
    match entries.iter_mut().find(|(k, _)| eq_ignore_case(k, key)) {
        Some((_, existing)) => merge(existing, value),
        None => entries.push((key.to_string(), value)),
    }
}

/// The process names of running JetBrains IDEs, sorted and without
/// duplicates.
pub fn running_ide_names(exe_names: &[String]) -> Vec<String> {
    let mut found: Vec<String> = exe_names
        .iter()
        .map(|name| {
            let lower = name.to_lowercase();
            if lower.ends_with(".exe") { name[..name.len() - 4].to_string() } else { name.clone() }
        })
        .filter(|name| {
            let lower = name.to_lowercase();
            let base = lower.strip_suffix("64").unwrap_or(&lower);
            IDE_LAUNCHERS.contains(&base)
        })
        .collect();
    found.sort_by_key(|name| name.to_lowercase());
    found.dedup_by(|a, b| eq_ignore_case(a, b));
    found
}

/// A <product><year>.<n> folder name, such as PyCharm2024.1.
pub fn is_version_folder_name(name: &str) -> bool {
    let Some((product, minor)) = name.split_once('.') else { return false };
    let digits = product.len().saturating_sub(4);
    !minor.is_empty()
        && minor.chars().all(|c| c.is_ascii_digit())
        && product.len() >= 5
        && product.starts_with(|c: char| c.is_ascii_alphabetic())
        && product.chars().all(|c| c.is_ascii_alphanumeric())
        && product[digits..].chars().all(|c| c.is_ascii_digit())
}

/// The analysis-only jetbrains target. `system_root` is `None` outside tests.
pub struct JetBrains {
    meta: TargetMeta,
    pub(super) system_root: Option<String>,
}

impl Default for JetBrains {
    fn default() -> Self {
        JetBrains {
            meta: TargetMeta::new(
                "jetbrains",
                "JetBrains IDE caches",
                Category::Developer,
                Risk::Low,
                "Analysis only: reports the size of the caches and indexes of each JetBrains IDE version. Clean them \
                 from the IDE (File | Invalidate Caches, or Help | Delete Leftover IDE Directories for old versions); \
                 Resik does not delete anything here.",
            ),
            system_root: None,
        }
    }
}

impl JetBrains {
    fn root(&self) -> String {
        self.system_root.clone().unwrap_or_else(default_system_root)
    }

    /// (product, path) for every caches or index folder in an IDE system
    /// folder.
    fn cache_folders(root: &str) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for (product, ide) in real_subfolders(root) {
            for name in ["caches", "index"] {
                let path = super::join(&ide, name);
                if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && !filesystem::is_reparse(&m)) {
                    found.push((product.clone(), path));
                }
            }
        }
        found
    }
}

impl Target for JetBrains {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let root = self.root();
        if Self::cache_folders(&root).is_empty() {
            return Ok(Detection::missing(&format!("No JetBrains IDE caches in {root}")));
        }
        Ok(Detection { available: true, details: root })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let root = self.root();
        let (mut bytes, mut unreadable) = (0u64, 0u64);
        let mut products: Vec<(String, u64)> = Vec::new();
        for (product, path) in Self::cache_folders(&root) {
            let size = filesystem::measure_directory(Path::new(&path));
            bytes += size.bytes;
            unreadable += size.unreadable;
            add_to(&mut products, &product, size.bytes, |total, more| *total += more);
        }
        let listed: Vec<String> =
            products.iter().map(|(product, bytes)| format!("{product} {}", format_size_u64(Some(*bytes)))).collect();
        let mut details = format!(
            "{root} ({}). Use File | Invalidate Caches or Help | Delete Leftover IDE Directories in the IDE; Resik \
             does not clean them. For versions you no longer use, see jetbrains-leftovers.",
            listed.join(", ")
        );
        if unreadable > 0 {
            details.push_str(&format!(" {unreadable} folder(s) could not be read."));
        }
        Ok(Analysis { estimated_bytes: Some(bytes), details })
    }

    fn can_clean(&self) -> bool {
        false
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        Err("jetbrains is analysis only.".to_string())
    }
}

/// One IDE version: its name and the folders that exist, each with the root
/// it must stay inside.
struct Version {
    name: String,
    paths: Vec<(String, String)>,
}

impl Version {
    fn path_bufs(&self) -> Vec<PathBuf> {
        self.paths.iter().map(|(path, _)| PathBuf::from(path)).collect()
    }
}

/// The fields other than `meta` are `None` (or unset) outside tests.
pub struct JetBrainsLeftovers {
    meta: TargetMeta,
    pub(super) system_root: Option<String>,
    pub(super) config_root: Option<String>,
    pub(super) running_ides: Option<Box<RunningIdesFn>>,
    pub(super) apps: AppControl,
}

impl Default for JetBrainsLeftovers {
    fn default() -> Self {
        JetBrainsLeftovers {
            meta: TargetMeta::new(
                "jetbrains-leftovers",
                "JetBrains IDE version data",
                Category::Developer,
                Risk::High,
                "Deletes all data of JetBrains IDE versions you choose, typically ones that are no longer installed: \
                 caches, indexes, logs, plugins, settings, and Local History, in %LOCALAPPDATA%\\JetBrains and \
                 %APPDATA%\\JetBrains. Resik cannot tell which versions are still installed, so it asks about each \
                 version; it cannot be recovered. Asks to close a running JetBrains IDE first. Never chosen by --all \
                 or \"select all\".",
            )
            .explicit_only(),
            system_root: None,
            config_root: None,
            running_ides: None,
            apps: AppControl::default(),
        }
    }
}

impl JetBrainsLeftovers {
    fn roots(&self) -> [String; 2] {
        [
            self.system_root.clone().unwrap_or_else(default_system_root),
            self.config_root.clone().unwrap_or_else(|| super::join(&app_cache::roaming_app_data(), "JetBrains")),
        ]
    }

    /// The system and config roots, after the path safety checks.
    fn checked_roots(&self) -> Result<[String; 2], String> {
        let roots = self.roots();
        for root in &roots {
            if let Some(issue) = filesystem::safety_issue(root) {
                return Err(format!("Refusing to clean JetBrains IDE data in '{root}': {issue}"));
            }
        }
        Ok(roots)
    }

    fn running_ides(&self) -> Vec<String> {
        match &self.running_ides {
            Some(running) => running(),
            None if cfg!(test) => panic!("A test did not say which JetBrains IDEs run."),
            None => running_ide_names(&win::processes().into_iter().map(|p| p.exe_name).collect::<Vec<_>>()),
        }
    }

    /// One entry per IDE version found in the roots. Other folders (Toolbox,
    /// consentOptions) and links are left out.
    fn versions(roots: &[String]) -> Vec<Version> {
        let mut versions: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for base in roots {
            for (name, path) in real_subfolders(base) {
                if is_version_folder_name(&name) {
                    add_to(&mut versions, &name, vec![(path, base.clone())], |paths, more| paths.extend(more));
                }
            }
        }
        versions.into_iter().map(|(name, paths)| Version { name, paths }).collect()
    }

    fn version_cleanup(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        let accept_all = context.accept_all;
        let roots = self.checked_roots()?;
        let versions = Self::versions(&roots);
        if versions.is_empty() {
            return Ok(CleanOutcome::skipped("No JetBrains IDE data; nothing to clean."));
        }

        let protected = filesystem::protected_paths();
        let (mut removed, mut kept, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        let (mut measured, mut measured_complete) = (0i64, true);
        let free_before = win::free_space(&roots[0]);
        for version in &versions {
            let paths = version.path_bufs();
            let before = filesystem::measure_path_set(&paths);
            let listed: Vec<&str> = version.paths.iter().map(|(path, _)| path.as_str()).collect();
            let what = format!(
                "all data of {} ({}) in {}, including its settings, plugins, and Local History",
                version.name,
                format_size_u64(Some(before.bytes)),
                listed.join(" and ")
            );
            if accept_all {
                println!("Deleting {what} (you answered yes to all).");
            } else if !self.apps.ask(&format!("Delete {what}? It cannot be recovered. [y/N]")) {
                kept.push(version.name.clone());
                continue;
            }
            // An IDE could have been started while the question was open.
            if !self.running_ides().is_empty() {
                kept.push(format!("{} (an IDE was started)", version.name));
                continue;
            }

            let mut errors: Vec<String> = Vec::new();
            for (path, root) in &version.paths {
                match deletion::remove_directory_tree(path, root, &protected) {
                    Ok(tree) => errors.extend(tree.errors),
                    Err(error) => errors.push(error),
                }
            }
            let after = filesystem::measure_path_set(&paths);
            match crate::cleanup::reduction(&before, &after) {
                Some(bytes) => measured += bytes,
                None => measured_complete = false,
            }
            if errors.is_empty() {
                removed.push(version.name.clone());
            } else {
                failed.push(format!(
                    "{} ({} item(s) could not be deleted, for example {})",
                    version.name,
                    errors.len(),
                    errors[0]
                ));
            }
        }
        let free_after = win::free_space(&roots[0]);

        let attempted = removed.len() + failed.len();
        let mut parts = Vec::new();
        if !removed.is_empty() {
            parts.push(format!("Deleted: {}", removed.join(", ")));
        }
        if !failed.is_empty() {
            parts.push(format!("Not fully deleted: {}", failed.join("; ")));
        }
        if !kept.is_empty() {
            parts.push(format!("Kept: {}", kept.join(", ")));
        }
        let status = if attempted == 0 {
            Status::Skipped
        } else if failed.is_empty() {
            Status::Success
        } else if !removed.is_empty() || (measured_complete && measured > 0) {
            Status::PartialSuccess
        } else {
            Status::Failed
        };
        Ok(CleanOutcome {
            status,
            details: parts.join(". "),
            measured_bytes: (attempted > 0 && measured_complete).then_some(measured),
            free_space_change_bytes: if attempted > 0 { crate::cleanup::change(free_before, free_after) } else { None },
        })
    }
}

impl Target for JetBrainsLeftovers {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let roots = self.roots();
        if Self::versions(&roots).is_empty() {
            return Ok(Detection::missing(&format!("No JetBrains IDE data in {}", roots.join(" or "))));
        }
        Ok(Detection { available: true, details: roots.join(", ") })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let roots = self.checked_roots()?;
        let versions = Self::versions(&roots);
        let (mut total, mut unreadable) = (0u64, 0u64);
        let parts: Vec<String> = versions
            .iter()
            .map(|version| {
                let size = filesystem::measure_path_set(&version.path_bufs());
                total += size.bytes;
                unreadable += size.unreadable;
                format!("{} ({})", version.name, format_size_u64(Some(size.bytes)))
            })
            .collect();
        let mut details = format!(
            "{} IDE version(s), each with its settings, plugins, and Local History: {}",
            versions.len(),
            parts.join(", ")
        );
        if unreadable > 0 {
            details.push_str(&format!("; {unreadable} folder(s) could not be read"));
        }
        let running = self.running_ides();
        if !running.is_empty() {
            details
                .push_str(&format!(". {} is running; Resik will ask to close it before cleaning", running.join(", ")));
        }
        Ok(Analysis { estimated_bytes: Some(total), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// JetBrains has no command for this, so Resik deletes each version's
    /// folders itself, and only after the user confirms that version.
    /// --force does not answer these questions.
    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        if !context.can_prompt {
            return Ok(CleanOutcome::skipped(
                "JetBrains IDE data is removed only after you confirm each version, which needs a terminal. Nothing \
                 was removed.",
            ));
        }
        let running = self.running_ides();
        if !running.is_empty() {
            // Asks to close the running IDEs, also after "yes to all"; their
            // process names come from the launchers, so the check is repeated
            // with the JetBrains pattern afterwards.
            let names: Vec<&str> = running.iter().map(String::as_str).collect();
            let ide = AppSpec::new(&format!("JetBrains IDE ({})", running.join(", ")), &names, &[]);
            if let Some(refusal) =
                self.apps.close_for_cleanup(context, &ide, "IDE data", "Unsaved changes in the IDE may be lost.")
            {
                return Ok(refusal);
            }
            let running = self.running_ides();
            if !running.is_empty() {
                return Ok(CleanOutcome::skipped(&format!(
                    "A JetBrains IDE is still running ({}). Close it and run Resik again. Nothing was removed.",
                    running.join(", ")
                )));
            }
        }
        self.version_cleanup(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::TargetResult;
    use crate::process::testing::FakeApps;
    use crate::test_support::{TempDir, junction};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn analysis_only_target_reports_caches_and_indexes_per_ide_never_local_history() {
        let root = TempDir::new();
        root.file(r"PyCharm2023.1\caches\content.dat", 1000);
        root.file(r"PyCharm2023.1\index\stubs.dat", 2000);
        root.file(r"PyCharm2023.1\LocalHistory\changes.dat", 5000);
        root.file(r"IntelliJIdea2025.2\caches\x.dat", 300);
        root.file(r"consentOptions\accepted", 10);
        let target = JetBrains { system_root: Some(root.str()), ..JetBrains::default() };
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(3300));
        assert!(
            result.message.starts_with(&format!(
                "{} (IntelliJIdea2025.2 300 B, PyCharm2023.1 2.9 KB). Use File | Invalidate Caches",
                root.str()
            )),
            "{}",
            result.message
        );
        assert!(!target.can_clean());
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Unsupported);
    }

    #[test]
    fn analysis_only_target_is_not_detected_without_ide_caches() {
        let root = TempDir::new();
        let target = JetBrains { system_root: Some(root.str()), ..JetBrains::default() };
        assert_eq!(analyze_target(&target).status, Status::Skipped);
    }

    /// PyCharmEdu2021.3 has both folders, Rider2024.1 only settings;
    /// consentOptions and Toolbox are not IDE versions.
    struct Setup {
        _base: TempDir,
        system: PathBuf,
        config: PathBuf,
        apps: FakeApps,
    }

    impl Setup {
        fn new() -> Self {
            let base = TempDir::new();
            base.file(r"Local\JetBrains\PyCharmEdu2021.3\index\stubs.dat", 1000);
            base.file(r"Local\JetBrains\PyCharmEdu2021.3\LocalHistory\changes.dat", 200);
            base.file(r"Roaming\JetBrains\PyCharmEdu2021.3\options\ide.xml", 30);
            base.file(r"Roaming\JetBrains\Rider2024.1\options\ide.xml", 400);
            base.file(r"Local\JetBrains\Toolbox\apps.json", 5000);
            base.file(r"Roaming\JetBrains\consentOptions\accepted", 10);
            let (system, config) = (base.path().join(r"Local\JetBrains"), base.path().join(r"Roaming\JetBrains"));
            Setup { _base: base, system, config, apps: FakeApps::new() }
        }

        /// IDEs run while the fake app is open.
        fn target(&self, ide: &'static str) -> JetBrainsLeftovers {
            let open = self.apps.open.clone();
            JetBrainsLeftovers {
                system_root: Some(self.system.to_string_lossy().into_owned()),
                config_root: Some(self.config.to_string_lossy().into_owned()),
                running_ides: Some(Box::new(move || {
                    if open.load(Ordering::SeqCst) { vec![ide.to_string()] } else { Vec::new() }
                })),
                apps: self.apps.control(),
                ..JetBrainsLeftovers::default()
            }
        }

        fn stubs(&self) -> PathBuf {
            self.system.join(r"PyCharmEdu2021.3\index\stubs.dat")
        }
    }

    fn prompting(accept_all: bool) -> CleanContext {
        CleanContext { can_prompt: true, accept_all }
    }

    fn version_prompts(apps: &FakeApps) -> Vec<String> {
        apps.prompts().into_iter().filter(|p| p.starts_with("Delete all data of ")).collect()
    }

    #[test]
    fn is_a_high_risk_explicit_only_target_that_can_clean() {
        let target = JetBrainsLeftovers::default();
        assert!(target.meta.explicit_only);
        assert_eq!(target.meta.risk, Risk::High);
        assert!(target.can_clean());
    }

    #[test]
    fn is_not_detected_without_ide_version_folders() {
        let empty = TempDir::new();
        let target = JetBrainsLeftovers {
            system_root: Some(empty.path().join("none-local").to_string_lossy().into_owned()),
            config_root: Some(empty.path().join("none-roaming").to_string_lossy().into_owned()),
            ..JetBrainsLeftovers::default()
        };
        assert!(analyze_target(&target).message.starts_with("Not detected: "));
    }

    #[test]
    fn measures_every_ide_version_in_both_folders_and_nothing_else() {
        let setup = Setup::new();
        let result = analyze_target(&setup.target("idea64"));
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(1630));
        assert_eq!(
            result.message,
            "2 IDE version(s), each with its settings, plugins, and Local History: PyCharmEdu2021.3 (1.2 KB), \
             Rider2024.1 (400 B)"
        );
        assert!(setup.stubs().exists());
    }

    #[test]
    fn says_to_close_a_running_ide() {
        let setup = Setup::new();
        setup.apps.set_open(true);
        assert!(
            analyze_target(&setup.target("pycharm64"))
                .message
                .ends_with(". pycharm64 is running; Resik will ask to close it before cleaning")
        );
    }

    #[test]
    fn ignores_a_version_folder_that_is_a_junction() {
        let setup = Setup::new();
        let elsewhere = TempDir::new();
        elsewhere.file("x", 9000);
        junction(&setup.system.join("IntelliJIdea2025.1"), elsewhere.path());
        assert_eq!(analyze_target(&setup.target("idea64")).estimated_bytes, Some(1630));
    }

    #[test]
    fn deletes_both_folders_of_each_confirmed_version_and_nothing_else() {
        let setup = Setup::new();
        let result = clean_target(&setup.target("idea64"), None, prompting(false));
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1630));
        assert_eq!(result.message, "Deleted: PyCharmEdu2021.3, Rider2024.1");
        assert!(!setup.system.join("PyCharmEdu2021.3").exists());
        assert!(!setup.config.join("PyCharmEdu2021.3").exists());
        assert!(!setup.config.join("Rider2024.1").exists());
        assert!(setup.system.join(r"Toolbox\apps.json").exists());
        assert!(setup.config.join(r"consentOptions\accepted").exists());
        assert_eq!(setup.apps.prompts().len(), 2);
    }

    #[test]
    fn deletes_every_version_without_asking_after_yes_to_all() {
        let setup = Setup::new();
        let result = clean_target(&setup.target("idea64"), None, prompting(true));
        assert_eq!(result.message, "Deleted: PyCharmEdu2021.3, Rider2024.1");
        assert!(setup.system.join(r"Toolbox\apps.json").exists());
        assert!(setup.apps.prompts().is_empty());
    }

    #[test]
    fn asks_to_close_a_running_ide_even_after_yes_to_all_and_keeps_everything_when_declined() {
        let setup = Setup::new();
        setup.apps.set_open(true);
        setup.apps.answer("JetBrains IDE (rider64) is running", false);
        let result = clean_target(&setup.target("rider64"), None, prompting(true));
        assert_eq!(result.status, Status::Skipped);
        assert_eq!(result.message, "You kept JetBrains IDE (rider64) open. Nothing was removed.");
        assert!(setup.apps.stops().is_empty());
        assert!(setup.stubs().exists());
    }

    #[test]
    fn keeps_a_version_the_user_declines() {
        let setup = Setup::new();
        setup.apps.answer("Delete all data of Rider2024.1 ", false);
        let result = clean_target(&setup.target("idea64"), None, prompting(false));
        assert_eq!(result.status, Status::Success);
        assert_eq!(result.measured_bytes, Some(1230));
        assert_eq!(result.message, "Deleted: PyCharmEdu2021.3. Kept: Rider2024.1");
        assert!(setup.config.join(r"Rider2024.1\options\ide.xml").exists());
    }

    #[test]
    fn removes_nothing_and_asks_nothing_without_a_terminal() {
        for open in [false, true] {
            let setup = Setup::new();
            setup.apps.set_open(open);
            let result = clean_target(&setup.target("idea64"), None, CleanContext::default());
            assert_eq!(result.status, Status::Skipped);
            assert!(setup.apps.prompts().is_empty());
            assert!(setup.apps.stops().is_empty());
            assert!(setup.stubs().exists());
        }
    }

    #[test]
    fn closes_a_running_ide_after_asking_then_asks_about_each_version() {
        let setup = Setup::new();
        setup.apps.set_open(true);
        let result = clean_target(&setup.target("idea64"), None, prompting(false));
        assert_eq!(setup.apps.stops(), ["idea64"]);
        assert_eq!(version_prompts(&setup.apps).len(), 2);
        assert_ne!(result.status, Status::Skipped);
    }

    #[test]
    fn removes_nothing_when_the_ide_keeps_running_after_closing() {
        let setup = Setup::new();
        let target = JetBrainsLeftovers {
            running_ides: Some(Box::new(|| vec!["idea64".to_string()])),
            ..setup.target("idea64")
        };
        let result = clean_target(&target, None, prompting(false));
        assert!(result.message.starts_with("A JetBrains IDE is still running (idea64)."), "{}", result.message);
        assert!(setup.stubs().exists());
    }

    #[test]
    fn keeps_a_version_when_an_ide_is_started_while_asking() {
        let setup = Setup::new();
        let started = Arc::new(AtomicBool::new(false));
        let (asked, running) = (started.clone(), started.clone());
        let target = JetBrainsLeftovers {
            running_ides: Some(Box::new(move || {
                if running.load(Ordering::SeqCst) { vec!["rider64".to_string()] } else { Vec::new() }
            })),
            apps: AppControl {
                ask: Some(Box::new(move |_| {
                    asked.store(true, Ordering::SeqCst);
                    true
                })),
                ..AppControl::default()
            },
            ..setup.target("idea64")
        };
        let result: TargetResult = clean_target(&target, None, prompting(false));
        assert_eq!(result.status, Status::Skipped);
        assert!(result.message.contains("PyCharmEdu2021.3 (an IDE was started)"), "{}", result.message);
        assert!(setup.stubs().exists());
    }

    #[test]
    fn reports_a_version_it_could_not_fully_delete() {
        use std::os::windows::fs::OpenOptionsExt;
        let setup = Setup::new();
        let handle = std::fs::OpenOptions::new().read(true).share_mode(0).open(setup.stubs()).unwrap();
        let result = clean_target(&setup.target("idea64"), None, prompting(false));
        drop(handle);
        assert_eq!(result.status, Status::PartialSuccess);
        assert!(result.message.contains("Not fully deleted: PyCharmEdu2021.3 (1 item(s)"), "{}", result.message);
        assert!(!setup.config.join("Rider2024.1").exists());
    }

    #[test]
    fn recognizes_ide_launchers_but_not_the_toolbox_app() {
        let names: Vec<String> =
            ["pycharm64.exe", "idea64.exe", "jetbrains-toolbox.exe", "explorer.exe", "rider64.exe", "pycharm64.exe"]
                .map(String::from)
                .to_vec();
        assert_eq!(running_ide_names(&names), ["idea64", "pycharm64", "rider64"]);
    }

    #[test]
    fn recognizes_version_folder_names() {
        for name in ["PyCharm2024.1", "IntelliJIdea2025.2", "Rider2024.10"] {
            assert!(is_version_folder_name(name), "{name}");
        }
        for name in
            ["Toolbox", "consentOptions", "2024.1", "PyCharm24.1", "PyCharm2024.", "Py-Charm2024.1", "PyCharm2024.1.2"]
        {
            assert!(!is_version_folder_name(name), "{name}");
        }
    }
}
