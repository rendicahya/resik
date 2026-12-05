//! DirectX shader cache target (directx-shaders), from
//! WindowsCleanup/ShaderCache.ps1.
//!
//! Windows keeps compiled DirectX shaders in %LOCALAPPDATA%\D3DSCache; this is
//! the folder Disk Cleanup's "DirectX Shader Cache" item empties. There is no
//! command for it, so Resik deletes the folder's contents itself with
//! `measured_deletion` (links are not followed). Shaders in use by a running
//! game or app are skipped and reported. Windows rebuilds the cache, so games
//! may stutter or load slowly the first time afterwards. Driver-specific
//! caches (NVIDIA DXCache, AMD DxCache) are not touched.

use std::path::Path;

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

pub struct ShaderCache {
    meta: TargetMeta,
    /// %LOCALAPPDATA%, unless a test points it elsewhere.
    local_app_data: Option<String>,
}

impl Default for ShaderCache {
    fn default() -> Self {
        ShaderCache {
            meta: TargetMeta::new(
                "directx-shaders",
                "DirectX shader cache",
                Category::Windows,
                Risk::Low,
                "Deletes the compiled shaders Windows keeps in %LOCALAPPDATA%\\D3DSCache. Windows rebuilds them, so \
                 games and 3D apps may load slowly or stutter the first time afterwards.",
            ),
            local_app_data: None,
        }
    }
}

impl ShaderCache {
    fn path(&self) -> String {
        let root = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        super::join(&root, "D3DSCache")
    }
}

impl Target for ShaderCache {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let path = self.path();
        if !Path::new(&path).is_dir() {
            return Ok(Detection::missing(&format!("No DirectX shader cache at {path}.")));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let path = self.path();
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Refusing to clean the DirectX shader cache: {issue}"));
        }
        let size = filesystem::measure_directory_content(Path::new(&path), "*");
        let mut details = format!("{path} ({} files)", size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let path = self.path();
        if !Path::new(&path).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No DirectX shader cache at {path}; nothing to clean.")));
        }
        cleanup::measured_deletion(&path, "*", "Close running games and 3D apps, then try again.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::TempDir;

    fn setup() -> (TempDir, ShaderCache) {
        let temp = TempDir::new();
        temp.file(r"D3DSCache\game1\shaders.idx", 1000);
        temp.file(r"D3DSCache\game2\shaders.val", 500);
        let target = ShaderCache { local_app_data: Some(temp.str()), ..ShaderCache::default() };
        (temp, target)
    }

    #[test]
    fn is_not_detected_without_a_d3dscache_folder() {
        let (temp, target) = setup();
        std::fs::remove_dir_all(temp.path().join("D3DSCache")).unwrap();
        assert!(analyze_target(&target).message.starts_with("Not detected: "));
    }

    #[test]
    fn measures_the_cache_without_changing_it() {
        let (temp, target) = setup();
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(1500));
        assert!(temp.path().join(r"D3DSCache\game1\shaders.idx").exists());
    }

    #[test]
    fn empties_the_cache_and_measures_what_was_removed() {
        let (temp, target) = setup();
        let result = clean_target(&target, Some(1500), CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1500));
        let cache = temp.path().join("D3DSCache");
        assert!(cache.is_dir());
        assert_eq!(std::fs::read_dir(cache).unwrap().count(), 0);
    }

    #[test]
    fn reports_partial_success_when_a_shader_file_is_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let (temp, target) = setup();
        let locked = temp.path().join(r"D3DSCache\game1\shaders.idx");
        let handle = std::fs::OpenOptions::new().read(true).share_mode(0).open(locked).unwrap();
        let result = clean_target(&target, None, CleanContext::default());
        drop(handle);
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(result.measured_bytes, Some(500));
        assert!(result.message.contains("could not be deleted"), "{}", result.message);
        assert!(result.message.ends_with("Close running games and 3D apps, then try again."));
    }
}
