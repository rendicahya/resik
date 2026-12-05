//! Internet Explorer temporary files target (ie-cache), from
//! WindowsCleanup/InternetCache.ps1.
//!
//! Internet Explorer is retired, but its download cache (WinINet's "Temporary
//! Internet Files") is still used by apps that download through WinINet. It is
//! %LOCALAPPDATA%\Microsoft\Windows\INetCache\IE (and INetCache\Low\IE for
//! low-integrity processes), split into folders with 8-character names. Resik
//! empties those folders and keeps them and container.dat, so WinINet treats
//! the deleted entries as not cached and downloads them again.
//!
//! Microsoft documents no command for this (RunDll32 InetCpl.cpl,
//! ClearMyTracksByProcess is undocumented), so Resik deletes the files itself.
//! Nothing else in INetCache is touched: Content.MSO and Content.Word belong to
//! Office, and Content.IE5 is a link. Cookies (INetCookies) and history are
//! kept, so apps that sign in through WinINet stay signed in.

use std::path::PathBuf;

use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

pub struct InternetCache {
    meta: TargetMeta,
    /// %LOCALAPPDATA%, unless a test points it elsewhere.
    local_app_data: Option<String>,
}

impl Default for InternetCache {
    fn default() -> Self {
        InternetCache {
            meta: TargetMeta::new(
                "ie-cache",
                "Internet Explorer temporary files",
                Category::Windows,
                Risk::Low,
                "Deletes the temporary internet files that Internet Explorer and apps using its download cache \
                 (WinINet) keep in %LOCALAPPDATA%\\Microsoft\\Windows\\INetCache\\IE. Cookies, history, and \
                 Office's files in INetCache are kept; the files are downloaded again when needed.",
            ),
            local_app_data: None,
        }
    }
}

/// A WinINet cache folder name: 8 upper-case letters or digits.
fn is_cache_folder_name(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

impl InternetCache {
    fn root(&self) -> String {
        let local = self.local_app_data.clone().unwrap_or_else(filesystem::local_app_data);
        super::join(&local, r"Microsoft\Windows\INetCache")
    }

    /// The WinINet cache folders (INetCache\IE\XXXXXXXX and
    /// INetCache\Low\IE\XXXXXXXX) that exist and are not links.
    fn folders(root: &str) -> Vec<String> {
        let mut found = Vec::new();
        for container in [super::join(root, "IE"), super::join(root, r"Low\IE")] {
            if !filesystem::is_real_folder(&container, root) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&container) else { continue };
            let mut names: Vec<String> = entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter(|e| e.metadata().is_ok_and(|m| !filesystem::is_reparse(&m)))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| is_cache_folder_name(name))
                .collect();
            names.sort_by_key(|name| name.to_lowercase());
            found.extend(names.iter().map(|name| super::join(&container, name)));
        }
        found
    }

    fn checked_root(&self) -> Result<String, String> {
        let root = self.root();
        if let Some(issue) = filesystem::safety_issue(&root) {
            return Err(format!("Refusing to clean temporary internet files: {issue}"));
        }
        Ok(root)
    }
}

impl Target for InternetCache {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let root = self.root();
        if Self::folders(&root).is_empty() {
            return Ok(Detection::missing(&format!("No temporary internet files in {root}.")));
        }
        Ok(Detection::found())
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let root = self.checked_root()?;
        let folders = Self::folders(&root);
        let paths: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
        let size = filesystem::measure_path_set(&paths);
        let mut details = format!("{} cache folder(s) in {root} ({} files)", folders.len(), size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        true
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        // Finds and checks the folders again instead of trusting the analysis.
        let root = self.checked_root()?;
        let folders = Self::folders(&root);
        if folders.is_empty() {
            return Ok(CleanOutcome::skipped("No temporary internet files; nothing to clean."));
        }
        cleanup::measured_folder_set_deletion(
            &folders,
            "the temporary internet files",
            "Files in use by a running app were skipped; close it and try again.",
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::{TempDir, junction};

    const INET: &str = r"Microsoft\Windows\INetCache";

    fn setup() -> (TempDir, InternetCache) {
        let temp = TempDir::new();
        for (relative, size) in [
            (r"IE\container.dat", 0),
            (r"IE\8C7TYNAB\logo_1.png", 500),
            (r"IE\CGEJFHU0\page_2.htm", 300),
            (r"Low\IE\J1RZGTJA\x_1.js", 200),
            (r"IE\notacache\keep", 40),
            (r"Content.Word\~WRS0001.tmp", 700),
            (r"Content.MSO\abc.png", 800),
        ] {
            temp.file(&format!(r"{INET}\{relative}"), size);
        }
        let target = InternetCache { local_app_data: Some(temp.str()), ..InternetCache::default() };
        (temp, target)
    }

    #[test]
    fn is_low_risk() {
        assert_eq!(InternetCache::default().meta().risk, Risk::Low);
    }

    #[test]
    fn is_not_detected_without_cache_folders() {
        let temp = TempDir::new();
        let target = InternetCache { local_app_data: Some(temp.str()), ..InternetCache::default() };
        assert!(analyze_target(&target).message.starts_with("Not detected: "));
    }

    #[test]
    fn measures_only_the_wininet_cache_folders() {
        let (_temp, target) = setup();
        assert_eq!(analyze_target(&target).estimated_bytes, Some(1000));
    }

    #[test]
    fn empties_the_cache_folders_and_keeps_container_dat_and_office_files() {
        let (temp, target) = setup();
        let result = clean_target(&target, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1000));
        let inet = temp.path().join(INET);
        assert!(inet.join(r"IE\8C7TYNAB").is_dir());
        assert!(!inet.join(r"IE\8C7TYNAB\logo_1.png").exists());
        assert!(!inet.join(r"Low\IE\J1RZGTJA\x_1.js").exists());
        for kept in [r"IE\container.dat", r"IE\notacache\keep", r"Content.Word\~WRS0001.tmp", r"Content.MSO\abc.png"] {
            assert!(inet.join(kept).exists(), "{kept}");
        }
    }

    #[test]
    fn skips_a_cache_folder_that_is_a_junction() {
        let (temp, target) = setup();
        let elsewhere = TempDir::new();
        let precious = elsewhere.file("precious", 9000);
        junction(&temp.path().join(format!(r"{INET}\IE\ABCDEFGH")), elsewhere.path());
        assert_eq!(analyze_target(&target).estimated_bytes, Some(1000));
        clean_target(&target, None, CleanContext::default());
        assert!(precious.exists());
    }

    #[test]
    fn recognizes_only_eight_character_upper_case_names() {
        assert!(is_cache_folder_name("8C7TYNAB"));
        assert!(!is_cache_folder_name("8c7tynab"));
        assert!(!is_cache_folder_name("8C7TYNA"));
        assert!(!is_cache_folder_name("notacache"));
    }
}
