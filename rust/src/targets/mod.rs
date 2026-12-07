//! The cleanup targets, one module per target or family of targets, ported
//! from the PowerShell version (the file each one comes from is named in its
//! header).

pub mod app_cache;
pub mod bun;
pub mod chocolatey;
pub mod chocolatey_files;
pub mod chromium;
pub mod composer;
pub mod conda;
pub mod dart;
pub mod defender;
pub mod delivery_optimization;
pub mod deno;
pub mod disk_cleanup;
pub mod edge;
pub mod error_reports;
pub mod firefox;
pub mod go;
pub mod gradle;
pub mod huggingface;
pub mod internet_cache;
pub mod jetbrains;
pub mod maven;
pub mod memory_dumps;
pub mod netbeans;
pub mod node_gyp;
pub mod npm;
pub mod nuget;
pub mod nvidia;
pub mod pip;
pub mod playwright;
pub mod pnpm;
pub mod poetry;
pub mod pytorch;
pub mod recycle_bin;
pub mod scoop;
pub mod screenshots;
pub mod shader_cache;
pub mod temp_files;
pub mod thumbnail_cache;
pub mod uv;
pub mod windows_logs;
pub mod windows_setup;
pub mod windows_update;
pub mod yarn;
pub mod zotero;

use std::path::Path;

/// `root\relative`, like PowerShell's Join-Path.
fn join(root: &str, relative: &str) -> String {
    Path::new(root).join(relative).to_string_lossy().into_owned()
}

/// Environment variables, read from the process unless a test supplies its
/// own (so tests never change the real environment). An empty value counts
/// as unset, as in PowerShell's `if ($env:NAME)`.
#[derive(Clone, Debug, Default)]
pub struct Env(Option<Vec<(String, String)>>);

impl Env {
    /// Only these variables are set.
    #[cfg(test)]
    pub fn fake(pairs: &[(&str, &str)]) -> Env {
        Env(Some(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()))
    }

    pub fn var(&self, name: &str) -> Option<String> {
        let value = match &self.0 {
            Some(pairs) => pairs.iter().find(|(k, _)| crate::util::eq_ignore_case(k, name)).map(|(_, v)| v.clone()),
            None => std::env::var(name).ok(),
        };
        value.filter(|v| !v.is_empty())
    }
}

/// "<path> (<n> files)", noting unreadable folders.
fn size_details(path: &str, size: &crate::filesystem::Size) -> String {
    let mut details = format!("{path} ({} files)", size.files);
    if size.unreadable > 0 {
        details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
    }
    details
}

/// Measures `path` for an analysis.
fn measured_analysis(path: &str) -> crate::model::Analysis {
    let size = crate::filesystem::measure_path_set(&[std::path::PathBuf::from(path)]);
    crate::model::Analysis { estimated_bytes: Some(size.bytes), details: size_details(path, &size) }
}

/// Runs a tool's clean command (timeout 30 minutes) through
/// `MeasuredCommand`, measuring `measure`; `in_profile` runs it in the user
/// profile folder (`native::tool_working_directory`).
fn tool_clean(
    tools: &crate::native::Tools,
    file: &Path,
    arguments: &[&str],
    measure: &str,
    in_profile: bool,
) -> crate::model::CleanOutcome {
    let mut command = crate::cleanup::MeasuredCommand::new(file, arguments);
    command.measure_paths = vec![std::path::PathBuf::from(measure)];
    command.timeout = std::time::Duration::from_secs(1800);
    command.working_directory = in_profile.then(crate::native::tool_working_directory);
    command.runner = tools.runner();
    command.run()
}

/// The single line `tool` prints for `arguments` (run in the user profile
/// folder when `in_profile`).
fn tool_line(
    tools: &crate::native::Tools,
    tool: &Path,
    arguments: &[&str],
    in_profile: bool,
) -> Result<String, String> {
    let folder = in_profile.then(crate::native::tool_working_directory);
    crate::native::single_line(&tools.run_in(tool, arguments, std::time::Duration::from_secs(60), folder.as_deref()))
}
