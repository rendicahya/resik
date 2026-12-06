//! The registered targets, in the order the help text and reports list them.
//! Targets are added here as they are ported from the PowerShell version.

use crate::model::Target;
use crate::targets::{
    defender::defender,
    delivery_optimization::DeliveryOptimization,
    error_reports::error_reports,
    internet_cache::InternetCache,
    memory_dumps::{CrashDumps, memory_dumps},
    nvidia::NvidiaShaders,
    recycle_bin::RecycleBin,
    screenshots::Screenshots,
    shader_cache::ShaderCache,
    temp_files::TempFiles,
    thumbnail_cache::ThumbnailCache,
    windows_logs::WindowsLogs,
    windows_setup::{windows_old, windows_setup_files},
    windows_update::WindowsUpdate,
};

pub fn targets() -> Vec<Box<dyn Target>> {
    vec![
        Box::new(RecycleBin::default()),
        Box::new(ShaderCache::default()),
        Box::new(ThumbnailCache::default()),
        Box::new(TempFiles::default()),
        Box::new(Screenshots::default()),
        Box::new(WindowsUpdate::default()),
        Box::new(WindowsLogs::default()),
        Box::new(DeliveryOptimization::default()),
        Box::new(defender()),
        Box::new(error_reports()),
        Box::new(memory_dumps()),
        Box::new(CrashDumps::default()),
        Box::new(windows_setup_files()),
        Box::new(windows_old()),
        Box::new(InternetCache::default()),
        Box::new(NvidiaShaders::default()),
    ]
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
        assert_eq!(
            ids,
            [
                "recycle-bin",
                "directx-shaders",
                "thumbnails",
                "temp-files",
                "screenshots",
                "windows-update",
                "windows-logs",
                "delivery-optimization",
                "defender",
                "error-reports",
                "memory-dumps",
                "crash-dumps",
                "windows-setup-files",
                "windows-old",
                "ie-cache",
                "nvidia-shaders"
            ]
        );
    }
}
