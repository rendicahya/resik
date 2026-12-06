//! Hugging Face Hub cache target (huggingface), from
//! DeveloperCleanup/HuggingFace.ps1
//! (https://huggingface.co/docs/huggingface_hub/guides/manage-cache).
//!
//! Uses the hf CLI, verified against huggingface_hub 2.2.0:
//!   hf cache prune --dry-run --cache-dir <dir> --format json   read-only preview
//!   hf cache prune --yes --cache-dir <dir> --format json       removes them
//! "hf cache prune" removes revisions that no branch or tag refers to, partial
//! downloads (*.incomplete), and shared blobs that no cached repo uses. Models
//! and datasets that a branch or tag still points to are kept. --format json
//! is passed because the default output depends on whether hf thinks an AI
//! agent is running it. In JSON mode the preview prints one line such as
//! {"dry_run": true, "revisions": 1, "incomplete": 1, "shared_blobs": 0,
//! "size": "3.5K"} (sizes in powers of 1000), and nothing when there is
//! nothing to prune.
//!
//! The cache directory is resolved the way huggingface_hub's constants.py
//! does: HF_HUB_CACHE, else HUGGINGFACE_HUB_CACHE, else <HF_HOME>\hub, where
//! HF_HOME defaults to <XDG_CACHE_HOME or ~\.cache>\huggingface. The validated
//! path is passed with --cache-dir so hf cleans exactly what Resik checked.
//! Tokens in HF_HOME are outside the hub cache and are never touched.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Env;
use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::json;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};
use crate::native::{self, RunStatus, Tools};

const NOT_FOUND: &str = "hf (the Hugging Face CLI) was not found on PATH.";

/// The validated hub cache directory.
pub fn cache_directory(env: &Env) -> Result<String, String> {
    let configured = env.var("HF_HUB_CACHE").or_else(|| env.var("HUGGINGFACE_HUB_CACHE")).unwrap_or_else(|| {
        let home = env.var("HF_HOME").unwrap_or_else(|| {
            let cache_home = env
                .var("XDG_CACHE_HOME")
                .unwrap_or_else(|| super::join(&env.var("USERPROFILE").unwrap_or_default(), ".cache"));
            super::join(&cache_home, "huggingface")
        });
        super::join(&home, "hub")
    });
    let cache_dir = filesystem::expand_configured_path(&configured).trim_end_matches('\\').to_string();
    if let Some(issue) = filesystem::safety_issue(&cache_dir) {
        return Err(format!("Refusing to clean the Hugging Face cache: {issue}"));
    }
    let path = Path::new(&cache_dir);
    if path.exists() && !path.is_dir() {
        return Err(format!("Refusing to clean '{cache_dir}': it is not a directory."));
    }
    Ok(crate::util::full_path(&cache_dir).unwrap_or(cache_dir))
}

/// Parses hf's size text ("500.0", "3.5K", "2.5M", "1.9G"), which uses
/// powers of 1000. The result is approximate because hf rounds it.
pub fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let unexpected = || format!("Unexpected size '{text}' from hf.");
    let (number, suffix) = match text.chars().last() {
        Some(c) if c.is_ascii_alphabetic() => (&text[..text.len() - 1], Some(c)),
        _ => (text, None),
    };
    // Like the PowerShell version: the suffix is matched ignoring case, but
    // only an uppercase one scales the number.
    let power = match suffix {
        None => 0,
        Some(c) if "KMGTPEZ".contains(c.to_ascii_uppercase()) => "KMGTPEZ".find(c).map_or(0, |i| i as i32 + 1),
        Some(_) => return Err(unexpected()),
    };
    let valid = !number.is_empty()
        && number.chars().next().is_some_and(|c| c.is_ascii_digit())
        && !number.ends_with('.')
        && number.chars().all(|c| c.is_ascii_digit() || c == '.')
        && number.matches('.').count() <= 1;
    if !valid {
        return Err(unexpected());
    }
    let value: f64 = number.parse().map_err(|_| unexpected())?;
    Ok((value * 1000f64.powi(power)).round() as u64)
}

/// What "hf cache prune --dry-run" reports.
#[derive(Debug, Default, PartialEq)]
pub struct PrunePreview {
    pub revisions: u64,
    pub incomplete: u64,
    pub shared_blobs: u64,
    /// Approximate.
    pub bytes: u64,
}

/// Reads the preview; all zero when hf printed nothing.
pub fn read_preview(stdout: &str, command: &str) -> Result<PrunePreview, String> {
    let unexpected = || format!("Unexpected output from '{command}'.");
    let Some(line) = stdout.lines().map(str::trim).rfind(|l| l.starts_with('{')) else {
        if !stdout.trim().is_empty() {
            return Err(unexpected());
        }
        return Ok(PrunePreview::default());
    };
    let preview = json::parse(line).map_err(|_| unexpected())?;
    let size = preview.get("size").and_then(|s| match s {
        json::Value::String(text) => Some(text.clone()),
        json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    let (Some(true), Some(size)) = (preview.get("dry_run").and_then(json::Value::as_bool), size) else {
        return Err(unexpected());
    };
    let count = |name: &str| preview.get(name).and_then(json::Value::as_u64).unwrap_or(0);
    Ok(PrunePreview {
        revisions: count("revisions"),
        incomplete: count("incomplete"),
        shared_blobs: count("shared_blobs"),
        bytes: parse_size(&size)?,
    })
}

pub struct HuggingFace {
    meta: TargetMeta,
    pub(super) tools: Tools,
    pub(super) env: Env,
}

impl Default for HuggingFace {
    fn default() -> Self {
        HuggingFace {
            meta: TargetMeta::new(
                "huggingface",
                "Hugging Face unused revisions",
                Category::Developer,
                Risk::Low,
                "Removes cached model and dataset revisions that no branch or tag refers to anymore, and interrupted \
                 downloads, by running \"hf cache prune\". The revisions your branches and tags point to are kept, and \
                 so are your login tokens. A removed revision is downloaded again if you ask for it by its commit \
                 hash.",
            ),
            tools: Tools::default(),
            env: Env::default(),
        }
    }
}

impl HuggingFace {
    fn preview(&self, hf: &Path, cache_dir: &str) -> Result<PrunePreview, String> {
        let run = self.tools.run(
            hf,
            &["cache", "prune", "--dry-run", "--cache-dir", cache_dir, "--format", "json"],
            Duration::from_secs(300),
        );
        if run.status != RunStatus::Success {
            return Err(native::failure_message(&run));
        }
        read_preview(&run.stdout, &run.command)
    }
}

impl Target for HuggingFace {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        Ok(match self.tools.resolve("hf", ".exe") {
            Some(hf) => Detection { available: true, details: hf.to_string_lossy().into_owned() },
            None => Detection::missing(NOT_FOUND),
        })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let hf = self.tools.resolve("hf", ".exe").ok_or(NOT_FOUND)?;
        let cache_dir = cache_directory(&self.env)?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(Analysis { estimated_bytes: Some(0), details: format!("No cache at {cache_dir}") });
        }
        let preview = self.preview(&hf, &cache_dir)?;
        let mut details = format!(
            "{cache_dir} ({} unused revision(s), {} incomplete download(s)",
            preview.revisions, preview.incomplete
        );
        if preview.shared_blobs > 0 {
            details.push_str(&format!(", {} unused shared file(s)", preview.shared_blobs));
        }
        details.push(')');
        Ok(Analysis { estimated_bytes: Some(preview.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let hf = self.tools.resolve("hf", ".exe").ok_or(NOT_FOUND)?;
        let cache_dir = cache_directory(&self.env)?;
        if !Path::new(&cache_dir).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No cache at {cache_dir}; nothing to clean.")));
        }
        let preview = self.preview(&hf, &cache_dir)?;
        if preview.revisions + preview.incomplete + preview.shared_blobs == 0 {
            return Ok(CleanOutcome::skipped("No unused revisions or incomplete downloads; nothing to clean."));
        }
        // The whole cache is measured, because the revisions hf removes share
        // files with the ones it keeps.
        let arguments = ["cache", "prune", "--yes", "--cache-dir", cache_dir.as_str(), "--format", "json"];
        let mut command = MeasuredCommand::new(&hf, &arguments);
        command.measure_paths = vec![PathBuf::from(&cache_dir)];
        command.timeout = Duration::from_secs(1800);
        command.runner = self.tools.runner();
        Ok(command.run())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::native::NativeRun;
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::test_support::TempDir;
    use std::sync::{Arc, Mutex};

    #[test]
    fn defaults_to_the_user_profiles_cache_huggingface_hub() {
        let profile = crate::win::user_profile();
        let env = Env::fake(&[("USERPROFILE", &profile)]);
        assert_eq!(cache_directory(&env).unwrap(), format!(r"{profile}\.cache\huggingface\hub"));
    }

    #[test]
    fn uses_the_variables_in_the_documented_order() {
        let names = ["XDG_CACHE_HOME", "HF_HOME", "HUGGINGFACE_HUB_CACHE", "HF_HUB_CACHE"];
        let cases = [
            (r"C:\xdg", r"C:\xdg\huggingface\hub"),
            (r"C:\hfhome", r"C:\hfhome\hub"),
            (r"C:\legacy", r"C:\legacy"),
            (r"C:\hub", r"C:\hub"),
        ];
        for (index, (value, expected)) in cases.iter().enumerate() {
            // Every variable of lower priority is set too, so the order is tested.
            let lower: Vec<(String, String)> =
                names[..index].iter().map(|n| (n.to_string(), format!(r"C:\lower-{n}"))).collect();
            let mut pairs: Vec<(&str, &str)> = lower.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            pairs.push((names[index], value));
            assert_eq!(cache_directory(&Env::fake(&pairs)).unwrap(), *expected, "{}", names[index]);
        }
    }

    #[test]
    fn refuses_a_protected_location_and_a_relative_path() {
        let profile = crate::win::user_profile();
        let error = cache_directory(&Env::fake(&[("HF_HUB_CACHE", &profile)])).unwrap_err();
        assert!(
            error.starts_with("Refusing to clean the Hugging Face cache:") && error.contains("protected"),
            "{error}"
        );
        let error = cache_directory(&Env::fake(&[("HF_HUB_CACHE", "hub")])).unwrap_err();
        assert!(error.contains("not a fully qualified local path"), "{error}");
    }

    #[test]
    fn reads_sizes_in_powers_of_1000() {
        for (text, bytes) in [("500.0", 500), ("3.5K", 3500), ("2.5M", 2_500_000), ("1.9G", 1_900_000_000)] {
            assert_eq!(parse_size(text), Ok(bytes), "{text}");
        }
        assert!(parse_size("3.5 KiB").unwrap_err().starts_with("Unexpected size"));
        assert!(parse_size("K").is_err());
    }

    struct Setup {
        temp: TempDir,
        cache: String,
        preview: Arc<Mutex<String>>,
        prune_fails: Arc<Mutex<bool>>,
        target: HuggingFace,
        calls: Calls,
    }

    fn setup() -> Setup {
        let temp = TempDir::new();
        temp.file(r"hub\models--org--m\snapshots\bbbb\w.bin", 3000);
        temp.file(r"hub\models--org--m\snapshots\aaaa\w.bin", 1000);
        let cache = temp.path().join("hub").to_string_lossy().into_owned();
        let preview = Arc::new(Mutex::new(
            r#"{"dry_run": true, "revisions": 1, "incomplete": 0, "shared_blobs": 0, "size": "3.0K"}"#.to_string(),
        ));
        let prune_fails = Arc::new(Mutex::new(false));
        let (shown, fails, removed) = (preview.clone(), prune_fails.clone(), cache.clone());
        let (tools, calls) = fake_tools(&[("hf", &[r"C:\fake\hf.exe"])], move |file, arguments| {
            let ok = NativeRun::fake(file, arguments, RunStatus::Success, "");
            if arguments.contains(&"--dry-run") {
                return ok.with_stdout(&format!("{}\n", shown.lock().unwrap()));
            }
            if *fails.lock().unwrap() {
                return NativeRun::failed(file, arguments, RunStatus::NonZeroExit, "hf.exe exited with code 1.", "");
            }
            std::fs::remove_dir_all(Path::new(&removed).join(r"models--org--m\snapshots\bbbb")).unwrap();
            ok.with_stdout("Cache deletion done. Saved 3.0K.\n{\"revisions_deleted\": 1, \"freed\": \"3.0K\"}\n")
        });
        let target = HuggingFace { tools, env: Env::fake(&[("HF_HUB_CACHE", &cache)]), ..HuggingFace::default() };
        Setup { temp, cache, preview, prune_fails, target, calls }
    }

    #[test]
    fn is_not_detected_without_the_hf_command() {
        let (tools, _calls) =
            fake_tools(&[], |file, arguments| NativeRun::fake(file, arguments, RunStatus::Success, ""));
        assert_eq!(analyze_target(&HuggingFace { tools, ..HuggingFace::default() }).status, Status::Skipped);
    }

    #[test]
    fn estimates_from_the_dry_run_of_hf_cache_prune_on_the_validated_folder() {
        let s = setup();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(3000));
        assert_eq!(result.message, format!("{} (1 unused revision(s), 0 incomplete download(s))", s.cache));
        let dry = calls_with(&s.calls, "--dry-run");
        assert_eq!(dry.len(), 1);
        assert_eq!(dry[0][1..].join(" "), format!("cache prune --dry-run --cache-dir {} --format json", s.cache));
        assert!(calls_with(&s.calls, "--yes").is_empty());
    }

    #[test]
    fn reports_zero_when_there_is_nothing_to_prune() {
        let s = setup();
        *s.preview.lock().unwrap() = String::new();
        assert_eq!(analyze_target(&s.target).estimated_bytes, Some(0));
    }

    #[test]
    fn fails_analysis_on_output_it_does_not_understand() {
        let s = setup();
        *s.preview.lock().unwrap() = "About to delete 1 unreferenced revision(s) (3.0K total).".to_string();
        let result = analyze_target(&s.target);
        assert_eq!(result.status, Status::Failed);
        assert!(result.message.contains("Unexpected output"), "{}", result.message);
    }

    #[test]
    fn does_not_run_hf_when_there_is_no_cache() {
        let s = setup();
        std::fs::remove_dir_all(&s.cache).unwrap();
        assert_eq!(analyze_target(&s.target).estimated_bytes, Some(0));
        assert!(s.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn runs_hf_cache_prune_yes_and_measures_the_whole_cache() {
        let s = setup();
        let result = clean_target(&s.target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(
            calls_with(&s.calls, "--yes"),
            [vec![r"C:\fake\hf.exe", "cache", "prune", "--yes", "--cache-dir", s.cache.as_str(), "--format", "json"]]
        );
        assert_eq!(result.measured_bytes, Some(3000));
        assert!(s.temp.path().join(r"hub\models--org--m\snapshots\aaaa\w.bin").exists());
    }

    #[test]
    fn skips_cleanup_when_the_preview_finds_nothing() {
        let s = setup();
        *s.preview.lock().unwrap() =
            r#"{"dry_run": true, "revisions": 0, "incomplete": 0, "shared_blobs": 0, "size": "0.0"}"#.to_string();
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::Skipped);
        assert!(calls_with(&s.calls, "--yes").is_empty());
    }

    #[test]
    fn reports_a_failed_prune() {
        let s = setup();
        *s.prune_fails.lock().unwrap() = true;
        assert_eq!(clean_target(&s.target, None, CleanContext::default()).status, Status::Failed);
    }
}
