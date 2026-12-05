//! Thumbnail cache target (thumbnails), from WindowsCleanup/ThumbnailCache.ps1.
//!
//! File Explorer keeps picture and video thumbnails in thumbcache_*.db files in
//! %LOCALAPPDATA%\Microsoft\Windows\Explorer; these are the files Disk
//! Cleanup's "Thumbnails" item removes. There is no command for it, so Resik
//! deletes only files matching thumbcache_*.db in that one folder. The icon
//! cache (iconcache_*.db) and everything else there is kept. Explorer keeps
//! some of these files open, and those are skipped and reported.

use std::path::Path;

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

const FILTER: &str = "thumbcache_*.db";

pub struct ThumbnailCache {
    meta: TargetMeta,
    /// %LOCALAPPDATA%, unless a test points it elsewhere.
    local_app_data: Option<String>,
}

impl Default for ThumbnailCache {
    fn default() -> Self {
        ThumbnailCache {
            meta: TargetMeta::new(
                "thumbnails",
                "Thumbnail cache",
                Category::Windows,
                Risk::Low,
                "Deletes the thumbnail cache files (thumbcache_*.db) of File Explorer. Your pictures and videos are \
                 not touched; Explorer creates the thumbnails again as you browse folders.",
            ),
            local_app_data: None,
        }
    }
}

impl ThumbnailCache {
    fn path(&self) -> String {
        let root = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        super::join(&root, r"Microsoft\Windows\Explorer")
    }
}

impl Target for ThumbnailCache {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let path = self.path();
        if !Path::new(&path).is_dir() {
            return Ok(Detection::missing(&format!("No thumbnail cache folder at {path}.")));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let path = self.path();
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Refusing to clean the thumbnail cache: {issue}"));
        }
        let size = filesystem::measure_directory_content(Path::new(&path), FILTER);
        Ok(Analysis {
            estimated_bytes: Some(size.bytes),
            details: format!(
                "{} ({} files; files File Explorer is using are kept)",
                super::join(&path, FILTER),
                size.files
            ),
        })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let path = self.path();
        if filesystem::measure_directory_content(Path::new(&path), FILTER).files == 0 {
            return Ok(CleanOutcome::skipped(&format!("No thumbnail cache files in {path}; nothing to clean.")));
        }
        cleanup::measured_deletion(
            &path,
            FILTER,
            "File Explorer keeps some of them open; closing Explorer windows can free more.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::TempDir;

    const EXPLORER: &str = r"Microsoft\Windows\Explorer";

    fn setup() -> (TempDir, ThumbnailCache) {
        let temp = TempDir::new();
        temp.file(&format!(r"{EXPLORER}\thumbcache_256.db"), 800);
        temp.file(&format!(r"{EXPLORER}\thumbcache_idx.db"), 200);
        temp.file(&format!(r"{EXPLORER}\iconcache_32.db"), 400);
        let target = ThumbnailCache { local_app_data: Some(temp.str()), ..ThumbnailCache::default() };
        (temp, target)
    }

    #[test]
    fn counts_only_thumbcache_files() {
        let (temp, target) = setup();
        let result = analyze_target(&target);
        assert_eq!(result.estimated_bytes, Some(1000));
        assert_eq!(
            result.message,
            format!(r"{}\{EXPLORER}\thumbcache_*.db (2 files; files File Explorer is using are kept)", temp.str())
        );
    }

    #[test]
    fn deletes_the_thumbcache_files_and_keeps_the_icon_cache() {
        let (temp, target) = setup();
        let result = clean_target(&target, Some(1000), CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1000));
        let left: Vec<String> = std::fs::read_dir(temp.path().join(EXPLORER))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["iconcache_32.db"]);
    }

    #[test]
    fn skips_when_there_are_no_thumbcache_files() {
        let (temp, target) = setup();
        std::fs::remove_file(temp.path().join(format!(r"{EXPLORER}\thumbcache_256.db"))).unwrap();
        std::fs::remove_file(temp.path().join(format!(r"{EXPLORER}\thumbcache_idx.db"))).unwrap();
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Skipped);
    }
}
