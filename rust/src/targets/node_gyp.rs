//! node-gyp target (node-gyp), from DeveloperCleanup/NodeGyp.ps1: downloaded
//! Node.js headers and import libraries.
//!
//! Verified against node-gyp's source (bin/node-gyp.js, lib/remove.js) only.
//! node-gyp keeps one folder per Node.js version in its devdir: --devdir or
//! npm_config_devdir when set, otherwise env-paths('node-gyp').cache, which is
//! %LOCALAPPDATA%\node-gyp\Cache on Windows. `node-gyp remove <version>`
//! deletes that version's folder (fs.rm recursive), but node-gyp is usually
//! only bundled inside npm and not on PATH, so Resik deletes the same folders
//! itself: only folders named like a version (26.1.0). node-gyp downloads
//! them again the next time a native module is built.

use std::path::Path;

use super::Env;
use super::app_cache::{
    app_root_detection, checked_app_root, existing_folders, folder_analysis, folder_cleanup, subfolders,
};
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

/// A folder name such as 26.1.0.
pub fn is_version_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

pub struct NodeGyp {
    meta: TargetMeta,
    pub(super) env: Env,
    pub(super) local_app_data: Option<String>,
}

impl Default for NodeGyp {
    fn default() -> Self {
        NodeGyp {
            meta: TargetMeta::new(
                "node-gyp",
                "node-gyp headers",
                Category::Developer,
                Risk::Low,
                "Deletes the Node.js headers node-gyp downloaded to build native modules (one folder per Node.js \
                 version in %LOCALAPPDATA%\\node-gyp\\Cache), like node-gyp remove. They are downloaded again when \
                 needed.",
            ),
            env: Env::default(),
            local_app_data: None,
        }
    }
}

impl NodeGyp {
    fn cache_path(&self) -> String {
        match self.env.var("npm_config_devdir").filter(|v| !v.trim().is_empty()) {
            Some(configured) => filesystem::expand_configured_path(&configured),
            None => {
                let local = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
                super::join(&local, r"node-gyp\Cache")
            }
        }
    }

    /// The version folders, after the safety checks.
    fn folders(&self) -> Result<Vec<String>, String> {
        let root = checked_app_root(&self.cache_path(), "node-gyp")?;
        let candidates: Vec<String> = subfolders(&root)
            .into_iter()
            .filter(|p| Path::new(p).file_name().is_some_and(|n| is_version_name(&n.to_string_lossy())))
            .collect();
        Ok(existing_folders(&candidates, &root))
    }
}

impl Target for NodeGyp {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(app_root_detection(&self.cache_path(), "node-gyp"))
    }

    fn analyze(&self) -> Result<Analysis, String> {
        Ok(folder_analysis(&self.folders()?, &self.cache_path(), None))
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        folder_cleanup(&self.folders()?, &self.cache_path(), "the node-gyp headers", None, context, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::TempDir;

    fn setup() -> (TempDir, NodeGyp) {
        let local = TempDir::new();
        local.file(r"node-gyp\Cache\26.1.0\include\node\node.h", 600);
        local.file(r"node-gyp\Cache\26.1.0\installVersion", 2);
        local.file(r"node-gyp\Cache\not-a-version\keep", 9);
        let target = NodeGyp { env: Env::fake(&[]), local_app_data: Some(local.str()), ..NodeGyp::default() };
        (local, target)
    }

    #[test]
    fn removes_the_version_folders_like_node_gyp_remove_and_keeps_other_folders() {
        let (local, target) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(602));
        assert!(!local.path().join(r"node-gyp\Cache\26.1.0").exists());
        assert!(local.path().join(r"node-gyp\Cache\not-a-version\keep").exists());
    }

    #[test]
    fn uses_npm_config_devdir_when_it_is_set() {
        let (_local, target) = setup();
        let other = TempDir::new();
        other.file(r"20.0.0\installVersion", 4);
        let target = NodeGyp { env: Env::fake(&[("npm_config_devdir", &other.str())]), ..target };
        assert_eq!(analyze_target(&target).estimated_bytes, Some(4));
    }

    #[test]
    fn version_names() {
        assert!(is_version_name("26.1.0"));
        assert!(!is_version_name("26.1"));
        assert!(!is_version_name("26.1.0-rc"));
        assert!(!is_version_name("a.b.c"));
    }
}
