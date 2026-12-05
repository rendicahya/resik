//! The registered targets, in the order the help text and reports list them.
//! Targets are added here as they are ported from the PowerShell version.

use crate::model::Target;
use crate::targets::{shader_cache::ShaderCache, temp_files::TempFiles, thumbnail_cache::ThumbnailCache};

pub fn targets() -> Vec<Box<dyn Target>> {
    vec![Box::new(ShaderCache::default()), Box::new(ThumbnailCache::default()), Box::new(TempFiles::default())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_valid_and_unique() {
        let catalog = targets();
        let mut ids: Vec<&str> = catalog.iter().map(|t| t.meta().id.as_str()).collect();
        assert!(ids.iter().all(|id| crate::model::is_valid_target_id(id)));
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    #[test]
    fn order_follows_the_powershell_catalog() {
        let ids: Vec<String> = targets().iter().map(|t| t.meta().id.clone()).collect();
        assert_eq!(ids, ["directx-shaders", "thumbnails", "temp-files"]);
    }
}
