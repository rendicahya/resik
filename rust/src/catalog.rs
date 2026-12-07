//! The registered targets, in the order the help text and reports list them.
//! Targets are added here as they are ported from the PowerShell version.

use crate::model::Target;
use crate::targets::{
    bun::Bun,
    chocolatey::Chocolatey,
    chocolatey_files::{choco_downloads, choco_installers, choco_leftovers, choco_logs, choco_shims},
    chromium::{self, ChromiumTarget},
    composer::Composer,
    conda::Conda,
    dart::Dart,
    defender::defender,
    delivery_optimization::DeliveryOptimization,
    deno::Deno,
    edge::EdgeProfile,
    error_reports::error_reports,
    firefox::firefox,
    go::{go_build, go_modules},
    gradle::Gradle,
    huggingface::HuggingFace,
    internet_cache::InternetCache,
    jetbrains::{JetBrains, JetBrainsLeftovers},
    maven::Maven,
    memory_dumps::{CrashDumps, memory_dumps},
    netbeans::netbeans,
    node_gyp::NodeGyp,
    npm::Npm,
    nuget::{NuGet, NuGetLegacy},
    nvidia::NvidiaShaders,
    pip::Pip,
    playwright::Playwright,
    pnpm::Pnpm,
    poetry::Poetry,
    pytorch::{torch_inductor, triton},
    recycle_bin::RecycleBin,
    scoop::{scoop_apps, scoop_cache, scoop_persist},
    screenshots::Screenshots,
    shader_cache::ShaderCache,
    temp_files::TempFiles,
    thumbnail_cache::ThumbnailCache,
    uv::Uv,
    windows_logs::WindowsLogs,
    windows_setup::{windows_old, windows_setup_files},
    windows_update::WindowsUpdate,
    yarn::Yarn,
    zotero::zotero,
};

pub fn targets() -> Vec<Box<dyn Target>> {
    let browser = |id: &'static str| chromium::browser_targets(id).into_iter().map(|t| Box::new(t) as Box<dyn Target>);
    let mut targets: Vec<Box<dyn Target>> = vec![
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
    ];
    targets.extend(browser("edge"));
    targets.push(Box::new(EdgeProfile::default()));
    targets.push(Box::new(InternetCache::default()));
    targets.push(Box::new(NvidiaShaders::default()));
    for id in ["chrome", "brave", "comet", "vivaldi"] {
        targets.extend(browser(id));
    }
    targets.push(Box::new(firefox()));
    for id in chromium::APP_IDS {
        targets.push(Box::new(ChromiumTarget::new(id, None)));
    }
    targets.push(Box::new(zotero()));
    targets.push(Box::new(Uv::default()));
    targets.push(Box::new(Pip::default()));
    targets.push(Box::new(Poetry::default()));
    targets.push(Box::new(Conda::default()));
    targets.push(Box::new(HuggingFace::default()));
    targets.push(Box::new(torch_inductor()));
    targets.push(Box::new(triton()));
    targets.push(Box::new(Npm::default()));
    targets.push(Box::new(Pnpm::default()));
    targets.push(Box::new(Yarn::default()));
    targets.push(Box::new(Bun::default()));
    targets.push(Box::new(NodeGyp::default()));
    targets.push(Box::new(Deno::default()));
    targets.push(Box::new(Composer::default()));
    targets.push(Box::new(go_build()));
    targets.push(Box::new(go_modules()));
    targets.push(Box::new(Dart::default()));
    targets.push(Box::new(Playwright::default()));
    targets.push(Box::new(scoop_apps()));
    targets.push(Box::new(scoop_cache()));
    targets.push(Box::new(scoop_persist()));
    targets.push(Box::new(Chocolatey::default()));
    targets.push(Box::new(choco_downloads()));
    targets.push(Box::new(choco_logs()));
    targets.push(Box::new(choco_leftovers()));
    targets.push(Box::new(choco_shims()));
    targets.push(Box::new(choco_installers()));
    targets.push(Box::new(NuGet::default()));
    targets.push(Box::new(NuGetLegacy::default()));
    targets.push(Box::new(JetBrainsLeftovers::default()));
    targets.push(Box::new(netbeans()));
    targets.push(Box::new(Gradle::default()));
    targets.push(Box::new(Maven::default()));
    targets.push(Box::new(JetBrains::default()));
    targets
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
                "edge-cache",
                "edge-code-cache",
                "edge-gpu-cache",
                "edge-service-workers",
                "edge-profile",
                "ie-cache",
                "nvidia-shaders",
                "chrome-cache",
                "chrome-code-cache",
                "chrome-gpu-cache",
                "chrome-service-workers",
                "brave-cache",
                "brave-code-cache",
                "brave-gpu-cache",
                "brave-service-workers",
                "comet-cache",
                "comet-code-cache",
                "comet-gpu-cache",
                "comet-service-workers",
                "vivaldi-cache",
                "vivaldi-code-cache",
                "vivaldi-gpu-cache",
                "vivaldi-service-workers",
                "firefox-cache",
                "claude-desktop-cache",
                "clickup-cache",
                "vscode-cache",
                "play-games-cache",
                "zotero-cache",
                "uv",
                "pip",
                "poetry",
                "conda",
                "huggingface",
                "torch-inductor",
                "triton",
                "npm",
                "pnpm",
                "yarn",
                "bun",
                "node-gyp",
                "deno",
                "composer",
                "go-build",
                "go-modules",
                "dart",
                "playwright",
                "scoop-apps",
                "scoop-cache",
                "scoop-persist",
                "choco",
                "choco-downloads",
                "choco-logs",
                "choco-leftovers",
                "choco-shims",
                "choco-installers",
                "nuget",
                "nuget-legacy",
                "jetbrains-leftovers",
                "netbeans-cache",
                "gradle",
                "maven",
                "jetbrains",
            ]
        );
    }
}
