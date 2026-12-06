//! Scoop targets (scoop-apps, scoop-cache, scoop-persist), from
//! DeveloperCleanup/Scoop.ps1 (https://scoop.sh/), verified against Scoop
//! v0.6.0:
//!   scoop-apps    "scoop cleanup *"    removes old versions of installed apps
//!   scoop-cache   "scoop cache rm *"   removes downloaded installers
//!   scoop-persist (no Scoop command)   deletes <root>\persist\<app> folders of
//!                                      apps with no <root>\apps\<app> folder
//! These are separate targets so that each reports its own result. Scoop
//! keeps persist data after "scoop uninstall" unless --purge is given, and has
//! no command to remove it later, so scoop-persist deletes the folders with
//! `remove_directory_tree`, one by one, after the user confirms each.
//! Neither command has a preview mode, so analysis reads the filesystem:
//!
//! - Scoop's root is SCOOP, else root_path in Scoop's config, else the folder
//!   that holds Scoop's shims folder. The download cache is SCOOP_CACHE, else
//!   cache_path in the config, else <root>\cache. The config is
//!   <root>\config.json if present (portable install), else
//!   XDG_CONFIG_HOME\scoop\config.json or ~\.config\scoop\config.json. This
//!   mirrors Scoop's lib\core.ps1.
//! - An app's old versions are the folders in <root>\apps\<app> other than
//!   "current" and the version "current" links to. Apps whose "current" is
//!   not a link are left out of the estimate.
//!
//! Global apps (installed with --global) need administrator rights and are
//! not cleaned. Scoop ships as scoop.cmd, so only fixed arguments are passed
//! to it.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Env;
use crate::cleanup::MeasuredCommand;
use crate::deletion;
use crate::filesystem;
use crate::json;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::native::Tools;
use crate::process::AppControl;
use crate::report::format_size_u64;
use crate::util::eq_ignore_case;

const NOT_FOUND: &str = "Scoop was not found on PATH.";
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;

/// Scoop's folders, each checked with the path safety rules.
#[derive(Debug, PartialEq, Eq)]
pub struct Location {
    pub root: String,
    pub apps: String,
    pub cache: String,
}

/// The folders that "scoop cleanup *" would remove, as far as can be told
/// from the filesystem, and the number of apps that could not be checked.
#[derive(Debug, PartialEq, Eq)]
pub struct OldVersions {
    pub folders: Vec<String>,
    pub unknown_apps: usize,
}

/// A folder in <root>\persist whose app is not installed.
pub struct Leftover {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Apps,
    Cache,
    Persist,
}

/// The folders directly in `path` that Get-ChildItem -Directory lists
/// without -Force: links to folders included, hidden and system ones left
/// out. `(name, path)` pairs.
fn listed_folders(path: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(path) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| {
            let Ok(metadata) = e.metadata() else { return false };
            metadata.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | 0x4) == 0
                && (metadata.is_dir() || (metadata.is_symlink() && e.path().is_dir()))
        })
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect()
}

pub fn old_versions(apps: &str) -> OldVersions {
    let mut folders = Vec::new();
    let mut unknown_apps = 0;
    for (_, app) in listed_folders(apps) {
        let versions: Vec<(String, PathBuf)> = listed_folders(&app.to_string_lossy())
            .into_iter()
            .filter(|(name, _)| !eq_ignore_case(name, "current"))
            .collect();
        if versions.is_empty() {
            continue;
        }
        let current = app.join("current");
        let metadata = std::fs::symlink_metadata(&current).ok();
        let target = match &metadata {
            Some(m) if filesystem::is_reparse(m) => std::fs::read_link(&current).ok(),
            _ => None,
        };
        let Some(target) = target else {
            if versions.len() > 1 || metadata.is_none() {
                unknown_apps += 1;
            }
            continue;
        };
        let target = target.to_string_lossy().trim_end_matches('\\').to_string();
        let current_version =
            Path::new(&target).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for (name, path) in versions {
            if !eq_ignore_case(&name, &current_version) {
                folders.push(path.to_string_lossy().into_owned());
            }
        }
    }
    OldVersions { folders, unknown_apps }
}

/// The folders in <root>\persist (links left out) whose app has no folder
/// in <root>\apps: data Scoop kept after the app was uninstalled.
pub fn leftover_persist(location: &Location) -> Vec<Leftover> {
    let persist = super::join(&location.root, "persist");
    let Ok(entries) = std::fs::read_dir(&persist) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && !filesystem::is_reparse(&m)))
        .map(|e| Leftover {
            name: e.file_name().to_string_lossy().into_owned(),
            path: e.path().to_string_lossy().into_owned(),
        })
        .filter(|l| !Path::new(&location.apps).join(&l.name).exists())
        .collect()
}

pub struct ScoopTarget {
    meta: TargetMeta,
    kind: Kind,
    pub(super) tools: Tools,
    pub(super) env: Env,
    pub(super) apps: AppControl,
}

fn scoop_target(kind: Kind, meta: TargetMeta) -> ScoopTarget {
    ScoopTarget { meta, kind, tools: Tools::default(), env: Env::default(), apps: AppControl::default() }
}

pub fn scoop_apps() -> ScoopTarget {
    scoop_target(
        Kind::Apps,
        TargetMeta::new(
            "scoop-apps",
            "Scoop old app versions",
            Category::Developer,
            Risk::Low,
            "Removes old versions of installed Scoop apps by running \"scoop cleanup *\". The current version of \
             every app and its persisted data are kept, but you can no longer switch back to an old version with \
             \"scoop reset\". Global apps are not cleaned.",
        ),
    )
}

pub fn scoop_cache() -> ScoopTarget {
    scoop_target(
        Kind::Cache,
        TargetMeta::new(
            "scoop-cache",
            "Scoop download cache",
            Category::Developer,
            Risk::Low,
            "Removes downloaded installers from the Scoop cache by running \"scoop cache rm *\". Installed apps are \
             not touched; Scoop downloads installers again if you reinstall an app.",
        ),
    )
}

pub fn scoop_persist() -> ScoopTarget {
    scoop_target(
        Kind::Persist,
        TargetMeta::new(
            "scoop-persist",
            "Scoop leftover app data",
            Category::Developer,
            Risk::High,
            "Deletes folders in Scoop's persist folder that belong to apps that are no longer installed. These hold \
             the apps' settings and data (for some apps, everything you saved in them), which a reinstall would have \
             reused. Scoop has no command for this, so Resik deletes each folder itself after you confirm that \
             folder; it cannot be recovered. Never chosen by --all or \"select all\".",
        )
        .explicit_only(),
    )
}

impl ScoopTarget {
    fn scoop(&self) -> Result<PathBuf, String> {
        self.tools.resolve("scoop", ".cmd").ok_or_else(|| NOT_FOUND.to_string())
    }

    /// A setting from Scoop's config file, if there is one.
    fn config_value(&self, shim_root: &str, name: &str) -> Result<Option<String>, String> {
        let mut config_file = super::join(shim_root, "config.json");
        if !Path::new(&config_file).is_file() {
            let config_home = self
                .env
                .var("XDG_CONFIG_HOME")
                .unwrap_or_else(|| super::join(&self.env.var("USERPROFILE").unwrap_or_default(), ".config"));
            config_file = super::join(&config_home, r"scoop\config.json");
        }
        if !Path::new(&config_file).is_file() {
            return Ok(None);
        }
        let read = std::fs::read_to_string(&config_file).map_err(|e| crate::util::io_reason(&e)).and_then(|text| {
            let bom = char::from_u32(0xFEFF).unwrap_or(' ');
            json::parse(text.strip_prefix(bom).unwrap_or(&text).trim()).map_err(|e| e.to_string())
        });
        let config = read.map_err(|reason| format!("Could not read Scoop's config file {config_file}: {reason}"))?;
        Ok(config.get(name).and_then(json::Value::as_str).filter(|v| !v.is_empty()).map(String::from))
    }

    fn location(&self, scoop: &Path) -> Result<Location, String> {
        // The shim lives in <root>\shims\scoop.cmd.
        let shim_root =
            scoop.parent().and_then(Path::parent).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let root = match self.env.var("SCOOP") {
            Some(root) => root,
            None => self.config_value(&shim_root, "root_path")?.unwrap_or_else(|| shim_root.clone()),
        };
        let cache = match self.env.var("SCOOP_CACHE") {
            Some(cache) => cache,
            None => self.config_value(&shim_root, "cache_path")?.unwrap_or_else(|| super::join(&root, "cache")),
        };
        let apps = super::join(&root, "apps");
        for path in [&root, &apps, &cache] {
            if let Some(issue) = filesystem::safety_issue(path) {
                return Err(format!("Refusing to clean Scoop: {issue}"));
            }
        }
        if !Path::new(&apps).is_dir() {
            return Err(format!("Scoop's apps folder was not found at {apps}."));
        }
        let full = |path: &str| crate::util::full_path(path).unwrap_or_else(|| path.to_string());
        Ok(Location { root: full(&root), apps: full(&apps), cache: full(&cache) })
    }

    fn persist_path(location: &Location) -> Result<String, String> {
        let persist = super::join(&location.root, "persist");
        if let Some(issue) = filesystem::safety_issue(&persist) {
            return Err(format!("Refusing to clean Scoop's persist folder: {issue}"));
        }
        Ok(persist)
    }

    fn clean_apps(&self) -> Result<CleanOutcome, String> {
        let scoop = self.scoop()?;
        let location = self.location(&scoop)?;
        let old = old_versions(&location.apps);
        if old.folders.is_empty() && old.unknown_apps == 0 {
            return Ok(CleanOutcome::skipped("No old app versions; nothing to clean."));
        }
        let arguments = ["cleanup", "*"];
        let mut command = MeasuredCommand::new(&scoop, &arguments);
        command.measure_paths = old.folders.iter().map(PathBuf::from).collect();
        command.free_space_path = Some(location.apps.clone());
        command.timeout = Duration::from_secs(1800);
        command.runner = self.tools.runner();
        let mut outcome = command.run();
        // Scoop stops at the first folder it cannot delete (an app that is running).
        let left = old.folders.iter().filter(|f| Path::new(f).exists()).count();
        if outcome.status == Status::Success && left > 0 {
            outcome.status = Status::PartialSuccess;
            outcome
                .details
                .push_str(&format!("; {left} old version folder(s) remain, possibly because the app is running"));
        }
        Ok(outcome)
    }

    fn clean_cache(&self) -> Result<CleanOutcome, String> {
        let scoop = self.scoop()?;
        let location = self.location(&scoop)?;
        let has_files = std::fs::read_dir(&location.cache)
            .is_ok_and(|entries| entries.flatten().any(|e| e.metadata().is_ok_and(|m| m.is_file())));
        if !has_files {
            return Ok(CleanOutcome::skipped(&format!("No downloads in {}; nothing to clean.", location.cache)));
        }
        // Scoop reports success even when it cannot delete a file, hence expect_empty.
        let arguments = ["cache", "rm", "*"];
        let mut command = MeasuredCommand::new(&scoop, &arguments);
        command.measure_paths = vec![PathBuf::from(&location.cache)];
        command.timeout = Duration::from_secs(1800);
        command.expect_empty = true;
        command.runner = self.tools.runner();
        Ok(command.run())
    }

    /// Scoop has no command for this ("scoop uninstall --purge" works only
    /// while the app is installed), so Resik deletes each folder itself, and
    /// only after the user confirms that folder. --force does not answer
    /// these.
    fn clean_persist(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        if !context.can_prompt {
            return Ok(CleanOutcome::skipped(
                "Leftover app data is removed only after you confirm each folder, which needs a terminal. Nothing \
                 was removed.",
            ));
        }
        let location = self.location(&self.scoop()?)?;
        let persist = Self::persist_path(&location)?;
        let leftovers = leftover_persist(&location);
        if leftovers.is_empty() {
            return Ok(CleanOutcome::skipped(&format!("No leftover app data in {persist}; nothing to clean.")));
        }

        let (mut removed, mut kept, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        let mut measured: i64 = 0;
        let mut measured_complete = true;
        let free_before = crate::win::free_space(&persist);
        for leftover in &leftovers {
            let paths = [PathBuf::from(&leftover.path)];
            let before = filesystem::measure_path_set(&paths);
            let what = format!(
                "the saved data of '{}' ({}) in {}",
                leftover.name,
                format_size_u64(Some(before.bytes)),
                leftover.path
            );
            if context.accept_all {
                println!("Deleting {what} (you answered yes to all).");
            } else if !self.apps.ask(&format!("Delete {what}? It cannot be recovered. [y/N]")) {
                kept.push(leftover.name.clone());
                continue;
            }
            // The app could have been installed again while the question was open.
            if Path::new(&location.apps).join(&leftover.name).exists() {
                kept.push(format!("{} (installed again)", leftover.name));
                continue;
            }
            let errors = match deletion::remove_directory_tree(&leftover.path, &persist, &filesystem::protected_paths())
            {
                Ok(removal) if removal.removed => Vec::new(),
                Ok(removal) => removal.errors,
                Err(error) => vec![error],
            };
            let after = filesystem::measure_path_set(&paths);
            if before.unreadable == 0 && after.unreadable == 0 {
                measured += before.bytes as i64 - after.bytes as i64;
            } else {
                measured_complete = false;
            }
            if errors.is_empty() {
                removed.push(leftover.name.clone());
            } else {
                failed.push(format!(
                    "{} ({} item(s) could not be deleted, for example {})",
                    leftover.name,
                    errors.len(),
                    errors[0]
                ));
            }
        }
        let free_after = crate::win::free_space(&persist);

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
            free_space_change_bytes: match (attempted > 0, free_before, free_after) {
                (true, Some(b), Some(a)) => Some(a as i64 - b as i64),
                _ => None,
            },
        })
    }
}

impl Target for ScoopTarget {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("scoop", ".cmd") {
            Some(scoop) => Detection { available: true, details: scoop.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let location = self.location(&self.scoop()?)?;
        match self.kind {
            Kind::Apps => {
                let old = old_versions(&location.apps);
                let paths: Vec<PathBuf> = old.folders.iter().map(PathBuf::from).collect();
                let size = filesystem::measure_path_set(&paths);
                let mut details = format!("{} old version folder(s) in {}", old.folders.len(), location.apps);
                if old.unknown_apps > 0 {
                    details.push_str(&format!("; {} app(s) could not be checked", old.unknown_apps));
                }
                if size.unreadable > 0 {
                    details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
                }
                Ok(Analysis { estimated_bytes: Some(size.bytes), details })
            }
            Kind::Cache => Ok(super::measured_analysis(&location.cache)),
            Kind::Persist => {
                let persist = Self::persist_path(&location)?;
                let leftovers = leftover_persist(&location);
                if leftovers.is_empty() {
                    return Ok(Analysis {
                        estimated_bytes: Some(0),
                        details: format!("No leftover app data in {persist}"),
                    });
                }
                let (mut total, mut unreadable) = (0, 0);
                let mut parts = Vec::new();
                for leftover in &leftovers {
                    let size = filesystem::measure_path_set(&[PathBuf::from(&leftover.path)]);
                    total += size.bytes;
                    unreadable += size.unreadable;
                    parts.push(format!("{} ({})", leftover.name, format_size_u64(Some(size.bytes))));
                }
                let mut details = format!(
                    "{} folder(s) in {persist} for apps that are not installed: {}",
                    leftovers.len(),
                    parts.join(", ")
                );
                if unreadable > 0 {
                    details.push_str(&format!("; {unreadable} folder(s) could not be read"));
                }
                Ok(Analysis { estimated_bytes: Some(total), details })
            }
        }
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        match self.kind {
            Kind::Apps => self.clean_apps(),
            Kind::Cache => self.clean_cache(),
            Kind::Persist => self.clean_persist(context),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::native::testing::{Calls, fake_tools};
    use crate::native::{NativeRun, RunStatus};
    use crate::process::testing::FakeApps;
    use crate::test_support::{TempDir, junction};
    use std::sync::{Arc, Mutex};

    type Clean = Arc<Mutex<Box<dyn Fn() + Send>>>;

    /// <root>\shims\scoop.cmd, two apps with an old version each (one is
    /// current), one app without a "current" link, and two cached downloads.
    /// The fake Scoop runs `clean` for every command.
    struct Setup {
        temp: TempDir,
        root: String,
        clean: Clean,
        calls: Calls,
        tools: Option<Tools>,
        env: Env,
    }

    fn setup() -> Setup {
        let temp = TempDir::new();
        temp.file(r"scoop\shims\scoop.cmd", 10);
        temp.file(r"scoop\apps\one\1.0\one.exe", 1000);
        temp.file(r"scoop\apps\one\2.0\one.exe", 1100);
        temp.file(r"scoop\apps\two\5.0\two.exe", 300);
        temp.file(r"scoop\apps\three\a\x", 40);
        temp.file(r"scoop\apps\three\b\x", 40);
        temp.file(r"scoop\cache\one#1.0#https_example.zip", 700);
        temp.file(r"scoop\cache\two#5.0#https_example.zip", 200);
        let root = temp.path().join("scoop").to_string_lossy().into_owned();
        junction(Path::new(&format!(r"{root}\apps\one\current")), Path::new(&format!(r"{root}\apps\one\2.0")));
        junction(Path::new(&format!(r"{root}\apps\two\current")), Path::new(&format!(r"{root}\apps\two\5.0")));
        let clean: Clean = Arc::new(Mutex::new(Box::new(|| {})));
        let run_clean = clean.clone();
        let shim = format!(r"{root}\shims\scoop.cmd");
        let (mut tools, calls) = fake_tools(&[], move |file, arguments| {
            (run_clean.lock().unwrap())();
            NativeRun::fake(file, arguments, RunStatus::Success, "")
        });
        tools.resolve = Some(Box::new(move |name, extension| {
            if name == "scoop" && extension == ".cmd" { vec![PathBuf::from(&shim)] } else { Vec::new() }
        }));
        let config = temp.path().join("config").to_string_lossy().into_owned();
        let env = Env::fake(&[("XDG_CONFIG_HOME", &config)]);
        Setup { temp, root, clean, calls, tools: Some(tools), env }
    }

    impl Setup {
        fn target(&mut self, make: fn() -> ScoopTarget) -> ScoopTarget {
            ScoopTarget { tools: self.tools.take().unwrap(), env: self.env.clone(), ..make() }
        }

        fn on_clean(&self, f: impl Fn() + Send + 'static) {
            *self.clean.lock().unwrap() = Box::new(f);
        }

        fn location(&mut self) -> Result<Location, String> {
            let target = self.target(scoop_apps);
            target.location(Path::new(&format!(r"{}\shims\scoop.cmd", self.root)))
        }
    }

    #[test]
    fn finds_the_root_from_the_shim_and_the_cache_under_it() {
        let mut s = setup();
        let root = s.root.clone();
        assert_eq!(
            s.location().unwrap(),
            Location { root: root.clone(), apps: format!(r"{root}\apps"), cache: format!(r"{root}\cache") }
        );
    }

    #[test]
    fn prefers_scoop_and_scoop_cache() {
        let mut s = setup();
        s.temp.dir(r"other-root\apps");
        let other = s.temp.path().join("other-root").to_string_lossy().into_owned();
        let cache = s.temp.path().join("other-cache").to_string_lossy().into_owned();
        s.env = Env::fake(&[("SCOOP", &other), ("SCOOP_CACHE", &cache)]);
        let location = s.location().unwrap();
        assert_eq!(location.root, other);
        assert_eq!(location.cache, cache);
    }

    #[test]
    fn reads_cache_path_from_the_user_config() {
        let mut s = setup();
        let custom = s.temp.path().join("configured-cache").to_string_lossy().into_owned();
        // With a byte order mark, as Windows PowerShell's Set-Content -Encoding UTF8 writes it.
        let bom = char::from_u32(0xFEFF).unwrap();
        let json = format!("{bom}{{\"cache_path\": \"{}\"}}", custom.replace('\\', "\\\\"));
        s.temp.dir(r"config\scoop");
        std::fs::write(s.temp.path().join(r"config\scoop\config.json"), json).unwrap();
        assert_eq!(s.location().unwrap().cache, custom);
    }

    #[test]
    fn prefers_a_portable_config_json_in_the_root() {
        let mut s = setup();
        let custom = s.temp.path().join("portable-cache").to_string_lossy().into_owned();
        let json = format!("{{\"cache_path\": \"{}\"}}", custom.replace('\\', "\\\\"));
        std::fs::write(Path::new(&s.root).join("config.json"), json).unwrap();
        assert_eq!(s.location().unwrap().cache, custom);
    }

    #[test]
    fn refuses_a_protected_cache_location() {
        let mut s = setup();
        s.env = Env::fake(&[("SCOOP_CACHE", &crate::win::user_profile())]);
        assert!(s.location().unwrap_err().contains("Refusing to clean Scoop"));
    }

    #[test]
    fn finds_old_versions_next_to_the_version_current_links_to() {
        let s = setup();
        let old = old_versions(&format!(r"{}\apps", s.root));
        assert_eq!(old, OldVersions { folders: vec![format!(r"{}\apps\one\1.0", s.root)], unknown_apps: 1 });
    }

    #[test]
    fn estimates_the_size_of_the_old_versions() {
        let mut s = setup();
        let result = analyze_target(&s.target(scoop_apps));
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(1000));
        assert!(result.message.contains("1 old version folder(s)"), "{}", result.message);
        assert!(result.message.contains("1 app(s) could not be checked"), "{}", result.message);
    }

    #[test]
    fn runs_scoop_cleanup_and_measures_the_removed_folders() {
        let mut s = setup();
        let old = format!(r"{}\apps\one\1.0", s.root);
        s.on_clean(move || std::fs::remove_dir_all(&old).unwrap());
        let result = clean_target(&s.target(scoop_apps), None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(s.calls.lock().unwrap()[0][1..], ["cleanup", "*"]);
        assert_eq!(result.measured_bytes, Some(1000));
        assert!(Path::new(&s.root).join(r"apps\one\2.0\one.exe").exists());
    }

    #[test]
    fn reports_partial_success_when_an_old_version_remains() {
        let mut s = setup();
        let result = clean_target(&s.target(scoop_apps), None, CleanContext::default());
        assert_eq!(result.status, Status::PartialSuccess);
        assert!(result.message.contains("1 old version folder(s) remain"), "{}", result.message);
    }

    #[test]
    fn estimates_the_size_of_the_download_cache() {
        let mut s = setup();
        assert_eq!(analyze_target(&s.target(scoop_cache)).estimated_bytes, Some(900));
    }

    fn empty_cache(root: &str) {
        for entry in std::fs::read_dir(format!(r"{root}\cache")).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
    }

    #[test]
    fn runs_scoop_cache_rm() {
        let mut s = setup();
        let root = s.root.clone();
        s.on_clean(move || empty_cache(&root));
        let result = clean_target(&s.target(scoop_cache), None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(s.calls.lock().unwrap()[0][1..], ["cache", "rm", "*"]);
        assert_eq!(result.measured_bytes, Some(900));
    }

    #[test]
    fn reports_partial_success_when_scoop_leaves_files_behind_but_exits_0() {
        let mut s = setup();
        let result = clean_target(&s.target(scoop_cache), None, CleanContext::default());
        assert_eq!(result.status, Status::PartialSuccess);
        assert!(result.message.contains("2 file(s) could not be removed"), "{}", result.message);
    }

    #[test]
    fn skips_an_empty_cache() {
        let mut s = setup();
        empty_cache(&s.root);
        s.on_clean(|| panic!("must not run"));
        assert_eq!(clean_target(&s.target(scoop_cache), None, CleanContext::default()).status, Status::Skipped);
    }

    /// "kept" is installed; "gone" and "old" were uninstalled.
    fn persist_setup() -> Setup {
        let s = setup();
        s.temp.file(r"scoop\apps\kept\1.0\kept.exe", 10);
        s.temp.file(r"scoop\persist\kept\settings.ini", 100);
        s.temp.file(r"scoop\persist\gone\settings.ini", 300);
        s.temp.file(r"scoop\persist\old\data\a.db", 500);
        s
    }

    fn prompting(accept_all: bool) -> CleanContext {
        CleanContext { can_prompt: true, accept_all }
    }

    fn persist_target(s: &mut Setup, apps: &FakeApps) -> ScoopTarget {
        ScoopTarget { apps: apps.control(), ..s.target(scoop_persist) }
    }

    #[test]
    fn scoop_persist_is_chosen_only_explicitly() {
        let target = scoop_persist();
        assert!(target.meta.explicit_only);
        assert_eq!(target.meta.risk, Risk::High);
    }

    #[test]
    fn lists_only_folders_of_apps_that_are_not_installed() {
        let mut s = persist_setup();
        let result = analyze_target(&s.target(scoop_persist));
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(800));
        assert!(result.message.contains("gone (") && result.message.contains("old ("), "{}", result.message);
        assert!(!result.message.contains("kept ("), "{}", result.message);
        assert!(Path::new(&s.root).join(r"persist\gone\settings.ini").exists());
    }

    #[test]
    fn ignores_a_persist_folder_that_is_a_junction() {
        let mut s = persist_setup();
        s.temp.file(r"elsewhere\x", 5000);
        junction(&Path::new(&s.root).join(r"persist\linked"), &s.temp.path().join("elsewhere"));
        assert_eq!(analyze_target(&s.target(scoop_persist)).estimated_bytes, Some(800));
    }

    #[test]
    fn deletes_each_confirmed_folder_and_keeps_installed_apps_data() {
        let mut s = persist_setup();
        let apps = FakeApps::new();
        apps.answer_all(true);
        let result = clean_target(&persist_target(&mut s, &apps), None, prompting(false));
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(800));
        assert!(!Path::new(&s.root).join(r"persist\gone").exists());
        assert!(!Path::new(&s.root).join(r"persist\old").exists());
        assert!(Path::new(&s.root).join(r"persist\kept\settings.ini").exists());
        assert_eq!(apps.prompts().len(), 2);
        assert!(apps.prompts()[0].starts_with("Delete the saved data of 'gone' (300 B) in "), "{}", apps.prompts()[0]);
    }

    #[test]
    fn deletes_every_folder_without_asking_after_yes_to_all() {
        let mut s = persist_setup();
        let apps = FakeApps::new();
        let result = clean_target(&persist_target(&mut s, &apps), None, prompting(true));
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert!(!Path::new(&s.root).join(r"persist\gone").exists());
        assert!(!Path::new(&s.root).join(r"persist\old").exists());
        assert!(Path::new(&s.root).join(r"persist\kept\settings.ini").exists());
        assert!(apps.prompts().is_empty());
    }

    #[test]
    fn removes_nothing_and_asks_nothing_without_a_terminal_even_after_yes_to_all() {
        for accept_all in [false, true] {
            let mut s = persist_setup();
            let apps = FakeApps::new();
            let context = CleanContext { can_prompt: false, accept_all };
            assert_eq!(clean_target(&persist_target(&mut s, &apps), None, context).status, Status::Skipped);
            assert!(apps.prompts().is_empty());
            assert!(Path::new(&s.root).join(r"persist\gone\settings.ini").exists());
        }
    }

    #[test]
    fn keeps_a_folder_the_user_declines() {
        let mut s = persist_setup();
        let apps = FakeApps::new();
        apps.answer("Delete the saved data of 'gone'", true);
        apps.answer("Delete the saved data of 'old'", false);
        let result = clean_target(&persist_target(&mut s, &apps), None, prompting(false));
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(300));
        assert!(result.message.contains("Kept: old"), "{}", result.message);
        assert!(Path::new(&s.root).join(r"persist\old\data\a.db").exists());
    }

    #[test]
    fn is_skipped_when_every_folder_is_declined() {
        let mut s = persist_setup();
        let apps = FakeApps::new();
        apps.answer_all(false);
        let result = clean_target(&persist_target(&mut s, &apps), None, prompting(false));
        assert_eq!(result.status, Status::Skipped);
        assert_eq!(result.measured_bytes, None);
        assert!(Path::new(&s.root).join(r"persist\gone\settings.ini").exists());
    }

    #[test]
    fn keeps_a_folder_whose_app_was_installed_again_while_asking() {
        let mut s = persist_setup();
        let reinstalled = Path::new(&s.root).join(r"apps\gone\1.0");
        let control = AppControl {
            ask: Some(Box::new(move |prompt: &str| {
                if prompt.contains("'gone'") {
                    std::fs::create_dir_all(&reinstalled).unwrap();
                }
                true
            })),
            ..AppControl::default()
        };
        let target = ScoopTarget { apps: control, ..s.target(scoop_persist) };
        let result = clean_target(&target, None, prompting(false));
        assert!(result.message.contains("gone (installed again)"), "{}", result.message);
        assert!(Path::new(&s.root).join(r"persist\gone\settings.ini").exists());
    }

    #[test]
    fn reports_a_folder_it_could_not_fully_delete() {
        use std::os::windows::fs::OpenOptionsExt;
        let mut s = persist_setup();
        let apps = FakeApps::new();
        apps.answer_all(true);
        let locked = Path::new(&s.root).join(r"persist\old\data\a.db");
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();
        let result = clean_target(&persist_target(&mut s, &apps), None, prompting(false));
        drop(held);
        assert_eq!(result.status, Status::PartialSuccess);
        assert!(result.message.contains("Not fully deleted: old (1 item(s)"), "{}", result.message);
        assert!(!Path::new(&s.root).join(r"persist\gone").exists());
    }
}
