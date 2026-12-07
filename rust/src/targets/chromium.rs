//! Chromium-based browsers and apps, from AppCleanup/Chromium.ps1: Microsoft
//! Edge, Google Chrome, Brave, Comet, Vivaldi, and the apps built on Electron
//! or CEF (the Claude desktop app, ClickUp, Visual Studio Code, Google Play
//! Games).
//!
//! None of them has a command-line option for clearing caches, so Resik
//! empties the cache folders itself. A browser keeps one folder per profile (a
//! folder in User Data with a Preferences file) and a few shared folders in
//! User Data; an app keeps the same folders directly in its data folder. Each
//! browser is split into parts that can be chosen separately:
//!   <browser>-cache            <profile>\Cache: "Cached images and files"
//!   <browser>-code-cache       <profile>\Code Cache: compiled JavaScript/WASM
//!   <browser>-gpu-cache        <profile>\GPUCache and Dawn caches, and the
//!                              shared ShaderCache, GrShaderCache,
//!                              GraphiteDawnCache, GPUPersistentCache
//!   <browser>-service-workers  <profile>\Service Worker: offline copies of web
//!                              apps and the service workers sites installed
//!                              (Medium and explicit-only: offline use and site
//!                              push notifications stop until the site is
//!                              visited again)
//! An app has one target, <app>-cache, with the first three parts (and, for VS
//! Code, CachedData and CachedExtensionVSIXs, which VS Code rebuilds or
//! downloads again). History, cookies, passwords, site storage, extensions, and
//! settings are never touched.
//!
//! The browser or app keeps these files open, so while it runs Resik asks to
//! close it (process.rs). Chromium keeps User Data\lockfile locked while it
//! runs, which finds the browser wherever it is installed; process names are
//! matched by path where they are ambiguous (chrome.exe is also Playwright's
//! Chromium, and claude.exe is also the Claude Code CLI).

use super::app_cache::{self, OwningApp};
use super::edge;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::process::{AppControl, AppSpec};

pub const PART_IDS: [&str; 4] = ["cache", "code-cache", "gpu-cache", "service-workers"];
#[cfg(test)]
pub const BROWSER_IDS: [&str; 5] = ["edge", "chrome", "brave", "comet", "vivaldi"];
pub const APP_IDS: [&str; 4] = ["claude-desktop", "clickup", "vscode", "play-games"];

/// The folders of one part; `profile_folders` are inside each profile,
/// `shared_folders` directly in User Data.
pub struct Part {
    pub id: &'static str,
    pub title: &'static str,
    pub risk: Risk,
    pub profile_folders: &'static [&'static str],
    pub shared_folders: &'static [&'static str],
    pub what: &'static str,
}

pub fn part(id: &str) -> Part {
    match id {
        "cache" => Part {
            id: "cache",
            title: "cached images and files",
            risk: Risk::Low,
            profile_folders: &["Cache"],
            shared_folders: &[],
            what: "cached web pages, images, and scripts (the Cache folder of every profile), like \"Cached images \
                   and files\" in its settings. Pages load a little slower until the cache fills again",
        },
        "code-cache" => Part {
            id: "code-cache",
            title: "compiled script cache",
            risk: Risk::Low,
            profile_folders: &["Code Cache"],
            shared_folders: &[],
            what: "compiled JavaScript and WebAssembly (the Code Cache folder of every profile). Sites compile their \
                   scripts again",
        },
        "gpu-cache" => Part {
            id: "gpu-cache",
            title: "GPU shader cache",
            risk: Risk::Low,
            profile_folders: &["GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache"],
            shared_folders: &["ShaderCache", "GrShaderCache", "GraphiteDawnCache", "GPUPersistentCache"],
            what: "compiled GPU shaders (GPUCache and the Dawn caches of every profile, and the shared shader \
                   caches). They are rebuilt as needed",
        },
        "service-workers" => Part {
            id: "service-workers",
            title: "service worker data",
            risk: Risk::Medium,
            profile_folders: &["Service Worker"],
            shared_folders: &[],
            what: "service worker data (the Service Worker folder of every profile): offline copies of web apps and \
                   the service workers sites installed. Sites install them again when you visit; until then, \
                   offline use and push notifications from those sites stop",
        },
        _ => panic!("Unknown Chromium part '{id}'."),
    }
}

/// One browser or app: where its data is and how to find it running.
pub struct Spec {
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    pub browser: bool,
    pub root: String,
    pub app: AppSpec,
    pub consequence: String,
    pub extra_folders: &'static [&'static str],
}

/// The spec of `id`, with its data under `local` (%LOCALAPPDATA%) or
/// `roaming` (%APPDATA%).
pub fn spec(id: &str, local: &str, roaming: &str) -> Spec {
    let tabs = |browser: &str| {
        format!(
            "Open tabs are closed without asking ({browser} offers to restore them), and downloads in progress stop."
        )
    };
    let lock = |root: &str| super::join(root, "lockfile");
    let browser =
        |id: &'static str, name: &'static str, category: Category, root: String, app: AppSpec, short: &str| Spec {
            id,
            name,
            category,
            browser: true,
            app: app.lock_file(&lock(&root)),
            root,
            consequence: tabs(short),
            extra_folders: &[],
        };
    let electron = |id: &'static str, name: &'static str, root: String, app: AppSpec, consequence: &str| Spec {
        id,
        name,
        category: Category::Apps,
        browser: false,
        app: app.lock_file(&lock(&root)),
        root,
        consequence: consequence.to_string(),
        extra_folders: &[],
    };
    match id {
        "edge" => browser(
            "edge",
            "Microsoft Edge",
            Category::Windows,
            edge::user_data_path(local),
            AppSpec::new("Microsoft Edge", &["msedge"], &[]),
            "Edge",
        ),
        "chrome" => browser(
            "chrome",
            "Google Chrome",
            Category::Apps,
            super::join(local, r"Google\Chrome\User Data"),
            AppSpec::new(
                "Google Chrome",
                &["chrome"],
                &[r"*\Google\Chrome\Application\chrome.exe", r"*\scoop\apps\googlechrome\*"],
            ),
            "Chrome",
        ),
        "brave" => browser(
            "brave",
            "Brave",
            Category::Apps,
            super::join(local, r"BraveSoftware\Brave-Browser\User Data"),
            AppSpec::new("Brave", &["brave"], &[]),
            "Brave",
        ),
        "comet" => browser(
            "comet",
            "Comet",
            Category::Apps,
            super::join(local, r"Perplexity\Comet\User Data"),
            AppSpec::new("Comet", &["comet"], &[]),
            "Comet",
        ),
        "vivaldi" => browser(
            "vivaldi",
            "Vivaldi",
            Category::Apps,
            super::join(local, r"Vivaldi\User Data"),
            AppSpec::new("Vivaldi", &["vivaldi"], &[]),
            "Vivaldi",
        ),
        "claude-desktop" => electron(
            "claude-desktop",
            "Claude desktop app",
            super::join(roaming, "Claude"),
            AppSpec::new("the Claude desktop app", &["claude"], &[r"*\WindowsApps\Claude_*", r"*\AnthropicClaude\*"]),
            "Chats are kept on your account; a reply being written stops.",
        ),
        "clickup" => electron(
            "clickup",
            "ClickUp",
            super::join(roaming, "ClickUp"),
            AppSpec::new("ClickUp", &["ClickUp"], &[]),
            "Unsaved edits in it may be lost.",
        ),
        "vscode" => Spec {
            extra_folders: &["CachedData", "CachedExtensionVSIXs"],
            ..electron(
                "vscode",
                "Visual Studio Code",
                super::join(roaming, "Code"),
                AppSpec::new("Visual Studio Code", &["Code"], &[]),
                "Its terminals and running tasks stop, and unsaved changes may be lost.",
            )
        },
        "play-games" => electron(
            "play-games",
            "Google Play Games",
            super::join(local, r"Google\Play Games\CEF\cache"),
            AppSpec::new("Google Play Games", &["*"], &[r"*\Google\Play Games\*"]),
            "A running game stops without saving.",
        ),
        _ => panic!("Unknown Chromium browser or app '{id}'."),
    }
}

/// The profile folders in a browser's User Data folder, links left out,
/// sorted by name.
pub fn profile_folders(root: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut found: Vec<(String, String)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else { continue };
        if !metadata.is_dir() || filesystem::is_reparse(&metadata) || !entry.path().join("Preferences").is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        found.push((name.to_lowercase(), entry.path().to_string_lossy().into_owned()));
    }
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// The existing, link-free folders of the given parts.
pub fn chromium_folders(spec: &Spec, part_ids: &[&str]) -> Result<Vec<String>, String> {
    let root = app_cache::checked_app_root(&spec.root, spec.name)?;
    let parts: Vec<Part> = part_ids.iter().map(|id| part(id)).collect();
    let profiles = if spec.browser { profile_folders(&root) } else { vec![root.clone()] };
    let mut candidates: Vec<String> = Vec::new();
    for part in &parts {
        candidates.extend(part.shared_folders.iter().map(|name| super::join(&root, name)));
    }
    for profile in &profiles {
        for part in &parts {
            candidates.extend(part.profile_folders.iter().map(|name| super::join(profile, name)));
        }
    }
    candidates.extend(spec.extra_folders.iter().map(|name| super::join(&root, name)));
    let mut unique: Vec<String> = Vec::new();
    for candidate in candidates {
        if !unique.iter().any(|u| crate::util::eq_ignore_case(u, &candidate)) {
            unique.push(candidate);
        }
    }
    Ok(app_cache::existing_folders(&unique, &root))
}

/// One target: a part of a browser, or an app's caches.
pub struct ChromiumTarget {
    meta: TargetMeta,
    spec_id: &'static str,
    /// The part, for a browser; `None` for an app.
    part_id: Option<&'static str>,
    /// %LOCALAPPDATA% and %APPDATA%, unless a test points them elsewhere.
    pub(super) local_app_data: Option<String>,
    pub(super) roaming_app_data: Option<String>,
    pub(super) apps: AppControl,
}

impl ChromiumTarget {
    /// `part_id` is required for a browser and ignored for an app.
    pub fn new(spec_id: &'static str, part_id: Option<&'static str>) -> Self {
        let spec = spec(spec_id, "", "");
        let kept = "History, cookies, passwords, site storage, extensions, and settings are kept.";
        let (id, name, risk, mut description, part_id) = if spec.browser {
            let part = part(part_id.expect("a browser target needs a part"));
            (
                format!("{spec_id}-{}", part.id),
                format!("{} {}", spec.name, part.title),
                part.risk,
                format!("Deletes {}'s {}. {kept}", spec.name, part.what),
                Some(part.id),
            )
        } else {
            let extra = if spec.extra_folders.is_empty() {
                String::new()
            } else {
                format!(", and {}", spec.extra_folders.join(" and "))
            };
            (
                format!("{spec_id}-cache"),
                format!("{} cache", spec.name),
                Risk::Low,
                format!(
                    "Deletes {}'s cached web files, compiled scripts, and GPU shader caches{extra}. They are rebuilt \
                     or downloaded again. Sign-in, settings, and app data are kept.",
                    spec.name
                ),
                None,
            )
        };
        description.push_str(&format!(" If {} is running, Resik asks to close it first.", spec.name));
        // Service worker data is more than a cache, so --all never picks it.
        let explicit_only = spec.browser && part_id == Some("service-workers");
        if explicit_only {
            description.push_str(" Never chosen by --all or \"select all\".");
        }
        let mut meta = TargetMeta::new(&id, &name, spec.category, risk, &description);
        if explicit_only {
            meta = meta.explicit_only();
        }
        if spec.browser {
            meta = meta.group(spec.name);
        }
        ChromiumTarget {
            meta,
            spec_id: spec.id,
            part_id,
            local_app_data: None,
            roaming_app_data: None,
            apps: AppControl::default(),
        }
    }

    /// Built on each call so tests can move the data folders.
    fn spec(&self) -> Spec {
        let local = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        let roaming = self.roaming_app_data.clone().unwrap_or_else(app_cache::roaming_app_data);
        spec(self.spec_id, &local, &roaming)
    }

    /// The parts this target covers: one for a browser, the caches for an app.
    fn part_ids(&self) -> Vec<&'static str> {
        match self.part_id {
            Some(part) => vec![part],
            None => vec!["cache", "code-cache", "gpu-cache"],
        }
    }

    fn label(&self, spec: &Spec) -> String {
        match self.part_id {
            Some(id) => format!("{} {}", spec.name, part(id).title),
            None => format!("the {} cache", spec.name),
        }
    }
}

/// One target per part of the browser.
pub fn browser_targets(browser_id: &'static str) -> Vec<ChromiumTarget> {
    PART_IDS.iter().map(|part| ChromiumTarget::new(browser_id, Some(part))).collect()
}

impl Target for ChromiumTarget {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let spec = self.spec();
        Ok(app_cache::app_root_detection(&spec.root, spec.name))
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let spec = self.spec();
        let folders = chromium_folders(&spec, &self.part_ids())?;
        let app = OwningApp { spec: &spec.app, control: &self.apps, consequence: &spec.consequence };
        Ok(app_cache::folder_analysis(&folders, &spec.root, Some(&app)))
    }

    fn can_clean(&self) -> bool {
        true
    }

    /// Finds the folders again instead of trusting the analysis.
    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        let spec = self.spec();
        let folders = chromium_folders(&spec, &self.part_ids())?;
        let app = OwningApp { spec: &spec.app, control: &self.apps, consequence: &spec.consequence };
        app_cache::folder_cleanup(&folders, &spec.root, &self.label(&spec), Some(&app), context, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::catalog;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::process::testing::FakeApps;
    use crate::test_support::{TempDir, junction};
    use crate::util::wildcard_match;

    fn prompting() -> CleanContext {
        CleanContext { can_prompt: true, accept_all: false }
    }

    /// Brave's User Data with two profiles; "Not a profile" has no
    /// Preferences file.
    fn brave() -> (TempDir, FakeApps) {
        let base = TempDir::new();
        let user_data = r"Local\BraveSoftware\Brave-Browser\User Data";
        for (file, size) in [
            (r"Default\Preferences", 10),
            (r"Default\Cache\Cache_Data\data_1", 1000),
            (r"Default\Code Cache\js\index", 200),
            (r"Default\GPUCache\data_0", 30),
            (r"Default\Service Worker\CacheStorage\x", 70),
            (r"Default\History", 50),
            (r"Default\Network\Cookies", 60),
            (r"Default\IndexedDB\db", 80),
            (r"Profile 1\Preferences", 10),
            (r"Profile 1\Cache\Cache_Data\data_2", 500),
            (r"Not a profile\Cache\x", 4000),
            (r"GrShaderCache\data_0", 400),
            ("Local State", 20),
        ] {
            base.file(&format!(r"{user_data}\{file}"), size);
        }
        (base, FakeApps::new())
    }

    fn target(base: &TempDir, apps: &FakeApps, spec_id: &'static str, part_id: Option<&'static str>) -> ChromiumTarget {
        let mut target = ChromiumTarget::new(spec_id, part_id);
        target.local_app_data = Some(base.path().join("Local").to_string_lossy().into_owned());
        target.roaming_app_data = Some(base.path().join("Roaming").to_string_lossy().into_owned());
        target.apps = apps.control();
        target
    }

    fn user_data(base: &TempDir) -> std::path::PathBuf {
        base.path().join(r"Local\BraveSoftware\Brave-Browser\User Data")
    }

    #[test]
    fn registers_four_parts_per_browser_with_service_workers_medium_and_explicit_only() {
        let catalog = catalog::targets();
        let find = |id: &str| catalog.iter().find(|t| t.meta().id == id).map(|t| t.meta().clone()).unwrap();
        for browser in ["chrome", "brave", "comet", "vivaldi"] {
            for part in ["cache", "code-cache", "gpu-cache"] {
                let meta = find(&format!("{browser}-{part}"));
                assert_eq!((meta.risk, meta.explicit_only, meta.category), (Risk::Low, false, Category::Apps));
            }
            let workers = find(&format!("{browser}-service-workers"));
            assert_eq!((workers.risk, workers.explicit_only), (Risk::Medium, true));
        }
    }

    #[test]
    fn measures_each_part_in_every_real_profile() {
        let (base, apps) = brave();
        for (part, bytes) in [("cache", 1500), ("code-cache", 200), ("gpu-cache", 430), ("service-workers", 70)] {
            let target = target(&base, &apps, "brave", Some(part));
            assert_eq!(analyze_target(&target).estimated_bytes, Some(bytes), "{part}");
        }
    }

    #[test]
    fn is_not_detected_without_browser_data() {
        let (base, apps) = brave();
        let result = analyze_target(&target(&base, &apps, "comet", Some("cache")));
        assert!(result.message.starts_with("Not detected: "), "{}", result.message);
    }

    #[test]
    fn empties_only_the_chosen_part_and_keeps_everything_else() {
        let (base, apps) = brave();
        let result = clean_target(&target(&base, &apps, "brave", Some("cache")), None, prompting());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1500));
        let data = user_data(&base);
        assert!(data.join(r"Default\Cache").is_dir());
        assert!(!data.join(r"Default\Cache\Cache_Data").exists());
        assert!(!data.join(r"Profile 1\Cache\Cache_Data\data_2").exists());
        for kept in [
            r"Default\Code Cache\js\index",
            r"Default\GPUCache\data_0",
            r"Default\Service Worker\CacheStorage\x",
            r"Default\History",
            r"Default\Network\Cookies",
            r"Default\IndexedDB\db",
            r"Not a profile\Cache\x",
            r"GrShaderCache\data_0",
        ] {
            assert!(data.join(kept).exists(), "{kept}");
        }
    }

    #[test]
    fn does_not_follow_a_cache_folder_that_is_a_junction() {
        let (base, apps) = brave();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file("precious", 9000);
        junction(&user_data(&base).join(r"Default\DawnCache"), elsewhere.path());
        let result = clean_target(&target(&base, &apps, "brave", Some("gpu-cache")), None, prompting());
        assert_eq!(result.measured_bytes, Some(430));
        assert!(precious.exists());
    }

    #[test]
    fn refuses_a_user_data_folder_that_is_a_junction() {
        let base = TempDir::new();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file(r"Default\Cache\precious", 9000);
        elsewhere.file(r"Default\Preferences", 1);
        base.dir(r"Local\BraveSoftware\Brave-Browser");
        junction(&base.path().join(r"Local\BraveSoftware\Brave-Browser\User Data"), elsewhere.path());
        let apps = FakeApps::new();
        let result = clean_target(&target(&base, &apps, "brave", Some("cache")), None, prompting());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean Brave data"), "{}", result.message);
        assert!(precious.exists());
    }

    #[test]
    fn asks_to_close_the_running_browser_then_cleans() {
        let (base, apps) = brave();
        apps.set_open(true);
        let result = clean_target(&target(&base, &apps, "brave", Some("code-cache")), None, prompting());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        let prompts = apps.prompts();
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].starts_with("Brave is running, so Brave compiled script cache cannot be deleted."));
        assert_eq!(apps.stops(), ["brave"]);
    }

    #[test]
    fn removes_nothing_when_closing_the_browser_is_declined() {
        let (base, apps) = brave();
        apps.set_open(true);
        apps.answer_all(false);
        let result = clean_target(&target(&base, &apps, "brave", Some("cache")), None, prompting());
        assert_eq!(result.status, Status::Skipped);
        assert!(user_data(&base).join(r"Default\Cache\Cache_Data\data_1").exists());
    }

    #[test]
    fn removes_nothing_from_a_running_browser_without_a_terminal() {
        let (base, apps) = brave();
        apps.set_open(true);
        let result = clean_target(&target(&base, &apps, "brave", Some("cache")), None, CleanContext::default());
        assert_eq!(result.status, Status::Skipped);
        assert!(apps.prompts().is_empty());
        assert!(user_data(&base).join(r"Default\Cache\Cache_Data\data_1").exists());
    }

    #[test]
    fn notes_a_running_browser_in_the_analysis() {
        let (base, apps) = brave();
        apps.set_open(true);
        let result = analyze_target(&target(&base, &apps, "brave", Some("cache")));
        assert!(result.message.ends_with(". Brave is running; Resik will ask to close it before cleaning"));
    }

    #[test]
    fn matches_chrome_only_by_its_own_install_folders_and_the_claude_desktop_app_not_by_the_cli() {
        let chrome = spec("chrome", "", "").app;
        assert!(!wildcard_match(
            &chrome.path_like[0],
            r"C:\Users\u\AppData\Local\ms-playwright\chromium-1\chrome-win64\chrome.exe"
        ));
        assert!(wildcard_match(&chrome.path_like[0], r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        let claude = spec("claude-desktop", "", "").app;
        let matches = |path: &str| claude.path_like.iter().filter(|p| wildcard_match(p, path)).count();
        assert_eq!(matches(r"C:\Users\u\scoop\apps\claude-code\current\claude.exe"), 0);
        assert_eq!(matches(r"C:\Program Files\WindowsApps\Claude_1.0.0.0_x64__abc\app\claude.exe"), 1);
    }

    #[test]
    fn every_spec_has_a_lock_file_in_its_data_folder() {
        for id in BROWSER_IDS.iter().chain(APP_IDS.iter()) {
            let spec = spec(id, r"C:\L", r"C:\R");
            assert_eq!(spec.app.lock_file, format!(r"{}\lockfile", spec.root), "{id}");
        }
    }

    #[test]
    fn registers_one_low_target_per_app() {
        let catalog = catalog::targets();
        for id in ["claude-desktop-cache", "clickup-cache", "vscode-cache", "play-games-cache"] {
            let target = catalog.iter().find(|t| t.meta().id == id).unwrap();
            assert_eq!(target.meta().risk, Risk::Low);
            assert!(target.meta().group.is_empty());
        }
    }

    #[test]
    fn empties_the_caches_and_vs_codes_extra_folders_keeping_settings_and_site_data() {
        let base = TempDir::new();
        for (file, size) in [
            (r"Roaming\Code\Cache\Cache_Data\f", 100),
            (r"Roaming\Code\Code Cache\js\g", 20),
            (r"Roaming\Code\GPUCache\h", 3),
            (r"Roaming\Code\CachedData\abc\i", 400),
            (r"Roaming\Code\CachedExtensionVSIXs\ext.vsix", 5000),
            (r"Roaming\Code\User\settings.json", 7),
            (r"Roaming\Code\Service Worker\x", 9),
        ] {
            base.file(file, size);
        }
        let apps = FakeApps::new();
        let target = target(&base, &apps, "vscode", None);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(5523));

        let result = clean_target(&target, None, prompting());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(5523));
        assert!(!base.path().join(r"Roaming\Code\CachedExtensionVSIXs\ext.vsix").exists());
        assert!(base.path().join(r"Roaming\Code\User\settings.json").exists());
        assert!(base.path().join(r"Roaming\Code\Service Worker\x").exists());
    }

    #[test]
    fn vivaldi_cache_finds_vivaldis_profiles_in_its_user_data_folder() {
        let base = TempDir::new();
        base.file(r"Local\Vivaldi\User Data\Default\Preferences", 1);
        base.file(r"Local\Vivaldi\User Data\Default\Cache\Cache_Data\d", 600);
        base.file(r"Local\Vivaldi\User Data\Default\History", 9);
        let apps = FakeApps::new();
        let target = target(&base, &apps, "vivaldi", Some("cache"));
        assert_eq!(analyze_target(&target).estimated_bytes, Some(600));
        assert_eq!(clean_target(&target, None, prompting()).measured_bytes, Some(600));
        assert!(base.path().join(r"Local\Vivaldi\User Data\Default\History").exists());
    }
}
