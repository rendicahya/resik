//! Zotero target (zotero-cache), from AppCleanup/Zotero.ps1: Zotero's web
//! cache.
//!
//! Zotero is built on Firefox and keeps Firefox's network cache (cache2) and
//! startup cache (startupCache) in its local profile,
//! %LOCALAPPDATA%\Zotero\Zotero\Profiles\<profile>. Both are rebuilt as
//! needed. Your library (zotero.sqlite and storage, in the Zotero data folder)
//! and the profile in %APPDATA% are not touched. Zotero has no command for
//! this, so Resik empties the two folders itself, asking to close Zotero first.

use super::app_cache::{AppFolderTarget, profile_caches};
use crate::model::{Category, Risk, TargetMeta};
use crate::process::{AppControl, AppSpec};

pub fn zotero() -> AppFolderTarget {
    AppFolderTarget {
        meta: TargetMeta::new(
            "zotero-cache",
            "Zotero cache",
            Category::Apps,
            Risk::Low,
            "Deletes Zotero's web and startup caches (cache2 and startupCache in \
             %LOCALAPPDATA%\\Zotero\\Zotero\\Profiles). Your library, attachments, and settings are kept. If Zotero \
             is running, Resik asks to close it first.",
        ),
        relative_root: r"Zotero\Zotero\Profiles",
        app_name: "Zotero",
        label: "the Zotero cache",
        consequence: "A sync or citation in progress stops.",
        app: AppSpec::new("Zotero", &["zotero"], &[]),
        candidates: profile_caches,
        remove_folder: false,
        local_app_data: None,
        apps: AppControl::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::clean_target;
    use crate::model::CleanContext;
    use crate::process::testing::FakeApps;
    use crate::test_support::TempDir;

    #[test]
    fn empties_cache2_and_startup_cache_only() {
        let local = TempDir::new();
        let profile = r"Zotero\Zotero\Profiles\abc.default";
        local.file(&format!(r"{profile}\cache2\entries\e"), 300);
        local.file(&format!(r"{profile}\startupCache\s"), 20);
        let kept = local.file(&format!(r"{profile}\safebrowsing\x"), 5);
        let apps = FakeApps::new();
        let target = AppFolderTarget { local_app_data: Some(local.str()), apps: apps.control(), ..zotero() };

        let result = clean_target(&target, None, CleanContext { can_prompt: true, accept_all: false });
        assert_eq!(result.measured_bytes, Some(320), "{}", result.message);
        assert!(kept.exists());
    }
}
