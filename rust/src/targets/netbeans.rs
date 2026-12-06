//! NetBeans target (netbeans-cache), from DeveloperCleanup/NetBeans.ps1: the
//! IDE's cache folders.
//!
//! NetBeans keeps a cache folder per version (or user directory) in
//! %LOCALAPPDATA%\NetBeans\Cache, such as Cache\28. The IDE rebuilds it
//! (scanning projects again) on the next start; deleting it while the IDE is
//! closed is the usual fix for a broken index. Settings live in
//! %APPDATA%\NetBeans and are kept. NetBeans has no command for this, so Resik
//! deletes the version folders itself. The IDE runs in java.exe started by its
//! launcher (netbeans64.exe), so closing it stops the launcher's child
//! processes too.

use super::app_cache::{AppFolderTarget, subfolders};
use crate::model::{Category, Risk, TargetMeta};
use crate::process::{AppControl, AppSpec};

pub fn netbeans_app() -> AppSpec {
    AppSpec::new("NetBeans", &["netbeans64", "netbeans"], &[]).include_children()
}

pub fn netbeans() -> AppFolderTarget {
    AppFolderTarget {
        meta: TargetMeta::new(
            "netbeans-cache",
            "NetBeans cache",
            Category::Developer,
            Risk::Low,
            "Deletes the NetBeans cache folders in %LOCALAPPDATA%\\NetBeans\\Cache (one per version). NetBeans \
             rebuilds them, scanning your projects again, on its next start. Settings are kept. If NetBeans is \
             running, Resik asks to close it first.",
        ),
        relative_root: r"NetBeans\Cache",
        app_name: "NetBeans",
        label: "the NetBeans cache",
        consequence: "Unsaved changes in the IDE may be lost.",
        app: netbeans_app(),
        candidates: subfolders,
        remove_folder: true,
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
    fn deletes_the_version_folders_and_asks_to_close_a_running_netbeans() {
        let local = TempDir::new();
        local.file(r"NetBeans\Cache\28\index\x", 70);
        local.file(r"NetBeans\Cache\29\y", 30);
        let apps = FakeApps::new();
        apps.set_open(true);
        let target = AppFolderTarget { local_app_data: Some(local.str()), apps: apps.control(), ..netbeans() };

        let result = clean_target(&target, None, CleanContext { can_prompt: true, accept_all: false });
        assert_eq!(result.measured_bytes, Some(100), "{}", result.message);
        assert!(!local.path().join(r"NetBeans\Cache\28").exists());
        assert!(local.path().join(r"NetBeans\Cache").is_dir());
        assert_eq!(apps.stops(), ["netbeans64,netbeans"]);
        assert!(target.app.include_children);
    }
}
