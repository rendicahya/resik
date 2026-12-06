//! Firefox target (firefox-cache), from AppCleanup/Firefox.ps1: Firefox's web
//! cache.
//!
//! Firefox keeps each profile's disk cache in a local profile folder,
//! %LOCALAPPDATA%\Mozilla\Firefox\Profiles\<profile>, apart from the profile
//! itself in %APPDATA%: the network cache (cache2) and the startup cache
//! (startupCache), the same folders as Zotero, which is built on Firefox. Both
//! are rebuilt as needed. Bookmarks, history, cookies, passwords, extensions,
//! and settings are in the profile in %APPDATA% and are not touched. Firefox
//! has no command for this, so Resik empties the two folders itself, asking to
//! close Firefox first. A profile created in another folder is not cleaned.
//!
//! Firefox is matched by path, because Playwright's Firefox is also
//! firefox.exe.

use super::app_cache::{AppFolderTarget, profile_caches};
use crate::model::{Category, Risk, TargetMeta};
use crate::process::{AppControl, AppSpec};

pub fn firefox_app() -> AppSpec {
    AppSpec::new(
        "Firefox",
        &["firefox"],
        &[
            r"*\Mozilla Firefox\firefox.exe",
            r"*\Firefox Developer Edition\firefox.exe",
            r"*\Firefox Nightly\firefox.exe",
            r"*\scoop\apps\firefox*",
            r"*\WindowsApps\Mozilla.Firefox*",
        ],
    )
}

pub fn firefox() -> AppFolderTarget {
    AppFolderTarget {
        meta: TargetMeta::new(
            "firefox-cache",
            "Firefox cache",
            Category::Apps,
            Risk::Low,
            "Deletes Firefox's cached web pages, images, and scripts, and its startup cache (cache2 and startupCache \
             in %LOCALAPPDATA%\\Mozilla\\Firefox\\Profiles), like \"Cached Web Content\" in its settings. Bookmarks, \
             history, cookies, passwords, extensions, and settings are kept. If Firefox is running, Resik asks to \
             close it first.",
        ),
        relative_root: r"Mozilla\Firefox\Profiles",
        app_name: "Firefox",
        label: "the Firefox cache",
        consequence: "Open tabs are closed without asking (Firefox offers to restore them), and downloads in \
                      progress stop.",
        app: firefox_app(),
        candidates: profile_caches,
        remove_folder: false,
        local_app_data: None,
        apps: AppControl::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::{CleanContext, Status, Target};
    use crate::process::testing::FakeApps;
    use crate::test_support::{TempDir, junction};
    use crate::util::wildcard_match;

    fn setup() -> (TempDir, FakeApps, AppFolderTarget) {
        let local = TempDir::new();
        let apps = FakeApps::new();
        let target = AppFolderTarget { local_app_data: Some(local.str()), apps: apps.control(), ..firefox() };
        (local, apps, target)
    }

    fn prompting() -> CleanContext {
        CleanContext { can_prompt: true, accept_all: false }
    }

    #[test]
    fn empties_cache2_and_startup_cache_in_every_local_profile_only() {
        let (local, _apps, target) = setup();
        let root = r"Mozilla\Firefox\Profiles";
        local.file(&format!(r"{root}\a.default-release\cache2\entries\e"), 700);
        local.file(&format!(r"{root}\a.default-release\startupCache\s"), 40);
        local.file(&format!(r"{root}\b.dev\cache2\entries\f"), 60);
        local.file(&format!(r"{root}\a.default-release\safebrowsing\x"), 5);
        local.file(&format!(r"{root}\a.default-release\thumbnails\t"), 6);

        assert_eq!(target.meta().category, Category::Apps);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(800));
        let result = clean_target(&target, None, prompting());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(800));
        let profiles = local.path().join(root);
        assert!(profiles.join(r"a.default-release\cache2").is_dir());
        assert!(profiles.join(r"a.default-release\safebrowsing\x").exists());
        assert!(profiles.join(r"a.default-release\thumbnails\t").exists());
    }

    #[test]
    fn is_not_detected_without_firefox_profiles() {
        let (_local, _apps, target) = setup();
        assert!(analyze_target(&target).message.starts_with("Not detected: "));
    }

    #[test]
    fn matches_firefox_by_its_install_folders_never_playwrights_firefox() {
        let app = firefox_app();
        for (path, count) in [
            (r"C:\Users\u\AppData\Local\ms-playwright\firefox-1466\firefox\firefox.exe", 0),
            (r"C:\Program Files\Mozilla Firefox\firefox.exe", 1),
            (r"C:\Users\u\scoop\apps\firefox\current\firefox.exe", 1),
        ] {
            assert_eq!(app.path_like.iter().filter(|p| wildcard_match(p, path)).count(), count, "{path}");
        }
    }

    #[test]
    fn asks_to_close_a_running_firefox_and_keeps_the_cache_when_declined() {
        let (local, apps, target) = setup();
        let cached = local.file(r"Mozilla\Firefox\Profiles\a\cache2\e", 10);
        apps.set_open(true);
        apps.answer_all(false);
        assert!(
            analyze_target(&target).message.ends_with("Firefox is running; Resik will ask to close it before cleaning")
        );
        assert_eq!(clean_target(&target, None, prompting()).status, Status::Skipped);
        assert!(apps.prompts()[0].starts_with("Firefox is running, so the Firefox cache cannot be deleted."));
        assert!(cached.exists());
    }

    #[test]
    fn skips_a_profile_that_is_a_junction() {
        let (local, _apps, target) = setup();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file(r"cache2\precious", 9000);
        local.file(r"Mozilla\Firefox\Profiles\a\cache2\e", 10);
        junction(&local.path().join(r"Mozilla\Firefox\Profiles\b"), elsewhere.path());
        assert_eq!(clean_target(&target, None, prompting()).measured_bytes, Some(10));
        assert!(precious.exists());
    }
}
