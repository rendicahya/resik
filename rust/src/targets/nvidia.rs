//! NVIDIA shader cache target (nvidia-shaders), from AppCleanup/Nvidia.ps1.
//!
//! The NVIDIA driver stores compiled DirectX and OpenGL shaders in
//!   %LOCALAPPDATA%\NVIDIA\DXCache and GLCache
//!   %USERPROFILE%\AppData\LocalLow\NVIDIA\DXCache, and
//!   LocalLow\NVIDIA\PerDriverVersion\DXCache and GLCache
//! and rebuilds them as games and apps run (the first runs may stutter a
//! little). The driver has no command for this, so Resik empties the folders
//! itself. Files that a running game or app has open are skipped and reported,
//! like directx-shaders; no app is closed, because any program using the GPU
//! can hold them.

use std::path::Path;

use super::app_cache;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

const PLACE: &str = "the NVIDIA shader cache";

pub struct NvidiaShaders {
    meta: TargetMeta,
    /// %LOCALAPPDATA%, unless a test points it elsewhere; LocalLow is next to it.
    local_app_data: Option<String>,
}

impl Default for NvidiaShaders {
    fn default() -> Self {
        NvidiaShaders {
            meta: TargetMeta::new(
                "nvidia-shaders",
                "NVIDIA shader cache",
                Category::Windows,
                Risk::Low,
                "Deletes the shaders the NVIDIA driver compiled for games and apps (DXCache and GLCache in \
                 %LOCALAPPDATA%\\NVIDIA and AppData\\LocalLow\\NVIDIA). The driver rebuilds them; games may stutter \
                 briefly the first time. Files in use by running programs are skipped.",
            ),
            local_app_data: None,
        }
    }
}

impl NvidiaShaders {
    /// The cache folders that exist, each a real folder inside its NVIDIA
    /// folder.
    fn folders(&self) -> Result<Vec<String>, String> {
        let local_app_data = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        let local = super::join(&local_app_data, "NVIDIA");
        let low = super::join(&app_cache::local_low(&local_app_data), "NVIDIA");
        let locations = [
            (&local, "DXCache"),
            (&local, "GLCache"),
            (&low, "DXCache"),
            (&low, r"PerDriverVersion\DXCache"),
            (&low, r"PerDriverVersion\GLCache"),
        ];
        let mut found = Vec::new();
        for (base, relative) in locations {
            if !Path::new(base).is_dir() {
                continue;
            }
            let base = app_cache::checked_app_root(base, "NVIDIA")?;
            found.extend(app_cache::existing_folders(&[super::join(&base, relative)], &base));
        }
        Ok(found)
    }
}

impl Target for NvidiaShaders {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        if self.folders()?.is_empty() {
            return Ok(Detection::missing("No NVIDIA shader cache folders."));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        Ok(app_cache::folder_analysis(&self.folders()?, PLACE, None))
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        app_cache::folder_cleanup(&self.folders()?, PLACE, PLACE, None, context, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::{TempDir, junction};

    fn setup() -> (TempDir, NvidiaShaders) {
        let base = TempDir::new();
        let target = NvidiaShaders {
            local_app_data: Some(base.path().join("Local").to_string_lossy().into_owned()),
            ..NvidiaShaders::default()
        };
        (base, target)
    }

    #[test]
    fn empties_the_driver_caches_in_local_and_locallow() {
        let (base, target) = setup();
        base.file(r"Local\NVIDIA\DXCache\a", 100);
        base.file(r"Local\NVIDIA\Other\keep", 1);
        base.file(r"LocalLow\NVIDIA\PerDriverVersion\DXCache\b", 50);

        assert_eq!(analyze_target(&target).estimated_bytes, Some(150));
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(150));
        assert!(base.path().join(r"Local\NVIDIA\Other\keep").exists());
        assert!(base.path().join(r"Local\NVIDIA\DXCache").is_dir());
    }

    #[test]
    fn is_not_detected_without_cache_folders() {
        let (base, target) = setup();
        base.dir(r"Local\NVIDIA\Other");
        assert_eq!(analyze_target(&target).message, "Not detected: No NVIDIA shader cache folders.");
    }

    #[test]
    fn refuses_an_nvidia_folder_that_is_a_junction() {
        let (base, target) = setup();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file(r"DXCache\precious", 9000);
        base.dir("Local");
        junction(&base.path().join(r"Local\NVIDIA"), elsewhere.path());
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Refusing to clean NVIDIA data"), "{}", result.message);
        assert!(precious.exists());
    }

    #[test]
    fn skips_a_cache_folder_that_is_a_junction() {
        let (base, target) = setup();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file("precious", 9000);
        base.file(r"Local\NVIDIA\GLCache\c", 10);
        junction(&base.path().join(r"Local\NVIDIA\DXCache"), elsewhere.path());
        assert_eq!(clean_target(&target, None, CleanContext::default()).measured_bytes, Some(10));
        assert!(precious.exists());
    }
}
