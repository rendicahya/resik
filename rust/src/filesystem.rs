//! Read-only filesystem helpers: path safety checks, size measurement, and
//! free disk space. Nothing in this file modifies the filesystem.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::util::{eq_ignore_case, expand_env_vars, full_path, is_drive_path, starts_with_ignore_case};
use crate::win;

pub const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// True when `metadata` (from `symlink_metadata` or a directory entry)
/// describes a symbolic link, junction, or other reparse point.
pub fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Locations that must never be cleaned, nor any folder that contains them.
pub fn protected_paths() -> Vec<String> {
    const VARIABLES: &[&str] = &[
        "SystemRoot",
        "windir",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
        "PUBLIC",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
    ];
    let folders = [
        &win::FOLDERID_DESKTOP,
        &win::FOLDERID_DOCUMENTS,
        &win::FOLDERID_MUSIC,
        &win::FOLDERID_PICTURES,
        &win::FOLDERID_VIDEOS,
        &win::FOLDERID_FAVORITES,
        &win::FOLDERID_STARTUP,
        &win::FOLDERID_ROAMING_APP_DATA,
        &win::FOLDERID_LOCAL_APP_DATA,
        &win::FOLDERID_PROGRAM_DATA,
        &win::FOLDERID_PROFILE,
        &win::FOLDERID_SYSTEM,
        &win::FOLDERID_WINDOWS,
        &win::FOLDERID_PROGRAM_FILES,
        &win::FOLDERID_PROGRAM_FILES_X86,
    ];

    let mut paths: Vec<String> = VARIABLES.iter().filter_map(|name| std::env::var(name).ok()).collect();
    paths.extend(folders.iter().filter_map(|id| win::known_folder(id)));
    // The folder holding all user profiles, such as C:\Users.
    if let Some(profile) = win::known_folder(&win::FOLDERID_PROFILE)
        && let Some(parent) = Path::new(&profile).parent()
    {
        paths.push(parent.to_string_lossy().into_owned());
    }

    paths.iter().filter(|p| is_drive_path(p)).filter_map(|p| full_path(p)).collect()
}

/// Explains why a directory must not be cleaned, or returns `None`.
///
/// Accepts only fully qualified local paths (`C:\...`). Rejects drive roots,
/// protected locations and their parent folders, and paths that are symbolic
/// links or junctions.
pub fn path_safety_issue(path: &str, protected: &[String]) -> Option<String> {
    if path.trim().is_empty() {
        return Some("The path is empty.".to_string());
    }
    // The stricter .NET Framework set of invalid path characters, plus
    // wildcards and a colon anywhere after the drive.
    let invalid = |c: char| (c as u32) < 32 || matches!(c, '"' | '<' | '>' | '|' | '*' | '?');
    if !is_drive_path(path) || path.chars().any(invalid) || path[2..].contains(':') {
        return Some(format!("'{path}' is not a fully qualified local path."));
    }

    let Some(full) = full_path(path) else {
        return Some(format!("'{path}' is not a fully qualified local path."));
    };
    if full.len() == 2 && full.ends_with(':') {
        return Some(format!("'{path}' is a drive root."));
    }

    for protected in protected {
        let protected = protected.trim_end_matches('\\');
        if protected.is_empty() {
            continue;
        }
        if eq_ignore_case(&full, protected) {
            return Some(format!("'{full}' is a protected location."));
        }
        if starts_with_ignore_case(protected, &format!("{full}\\")) {
            return Some(format!("'{full}' contains the protected location '{protected}'."));
        }
    }

    if let Ok(metadata) = fs::symlink_metadata(&full)
        && is_reparse(&metadata)
    {
        return Some(format!("'{full}' is a symbolic link or junction."));
    }
    None
}

/// `path_safety_issue` against the standard protected locations.
pub fn safety_issue(path: &str) -> Option<String> {
    path_safety_issue(path, &protected_paths())
}

/// Expands `%VARIABLES%` and a leading `~` in a path read from an environment
/// variable or a configuration file. The result is not trusted: it still has
/// to pass `path_safety_issue`.
pub fn expand_configured_path(path: &str) -> String {
    let mut expanded = expand_env_vars(path.trim());
    if expanded == "~" || expanded.starts_with("~\\") || expanded.starts_with("~/") {
        expanded = format!("{}{}", std::env::var("USERPROFILE").unwrap_or_default(), &expanded[1..]);
    }
    expanded.replace('/', "\\")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub files: u64,
    /// Folders that could not be listed; `bytes` is a lower bound when above
    /// zero.
    pub unreadable: u64,
}

impl Size {
    pub fn add(&mut self, other: Size) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.unreadable += other.unreadable;
    }
}

/// The total size of the files under a directory. Never follows symbolic
/// links or junctions, and does not count them. Files with several hard
/// links are counted once per link.
pub fn measure_directory(path: &Path) -> Size {
    let mut size = Size::default();
    let mut pending: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            size.unreadable += 1;
            continue;
        };
        for entry in entries {
            // Directory entries carry the data FindNextFile returned, so this
            // needs no further call and never follows a link.
            let Ok(metadata) = entry.and_then(|e| e.metadata().map(|m| (e.path(), m))) else {
                size.unreadable += 1;
                continue;
            };
            let (entry_path, metadata) = metadata;
            if is_reparse(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry_path);
            } else {
                size.bytes += metadata.len();
                size.files += 1;
            }
        }
    }
    size
}

/// Like `measure_directory`, but counts only the items directly inside
/// `path` whose names match `filter` (and everything under them). A missing
/// folder counts as empty.
pub fn measure_directory_content(path: &Path, filter: &str) -> Size {
    let mut size = Size::default();
    if !path.is_dir() {
        return size;
    }
    let Ok(entries) = fs::read_dir(path) else {
        size.unreadable += 1;
        return size;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            size.unreadable += 1;
            continue;
        };
        if !crate::util::wildcard_match(filter, &entry.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            size.unreadable += 1;
            continue;
        };
        if is_reparse(&metadata) {
            continue;
        }
        if metadata.is_dir() {
            size.add(measure_directory(&entry.path()));
        } else {
            size.bytes += metadata.len();
            size.files += 1;
        }
    }
    size
}

/// The total size of several directories (or single files); a missing one
/// counts as zero.
pub fn measure_path_set(paths: &[PathBuf]) -> Size {
    let mut size = Size::default();
    for path in paths {
        match fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => {
                size.bytes += metadata.len();
                size.files += 1;
            }
            Ok(metadata) if metadata.is_dir() => size.add(measure_directory(path)),
            _ => {}
        }
    }
    size
}

/// True when `path` is an existing folder inside (or equal to) `base`, and
/// neither it nor any folder between it and `base` is a link, so deletion
/// cannot be redirected outside `base`. `base` itself may be a link.
pub fn is_real_folder(path: &str, base: &str) -> bool {
    let (Some(base_full), Some(mut current)) = (full_path(base), full_path(path)) else {
        return false;
    };
    if !Path::new(&current).is_dir() {
        return false;
    }
    loop {
        if eq_ignore_case(&current, &base_full) {
            return true;
        }
        if !starts_with_ignore_case(&current, &format!("{base_full}\\")) {
            return false;
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) if !is_reparse(&metadata) => {}
            _ => return false,
        }
        match Path::new(&current).parent() {
            Some(parent) => current = parent.to_string_lossy().trim_end_matches('\\').to_string(),
            None => return false,
        }
    }
}

/// `%LOCALAPPDATA%`.
pub fn local_app_data() -> String {
    win::known_folder(&win::FOLDERID_LOCAL_APP_DATA).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, junction};

    fn none() -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn rejects_malformed_paths() {
        for path in ["", "  ", "relative\\x", r"\\server\share\x", r"C:x", r"C:\a*b", r"C:\a?b", r"C:\a:b", "C:\\a\"b"]
        {
            assert!(path_safety_issue(path, &none()).is_some(), "{path}");
        }
        assert_eq!(path_safety_issue("", &none()).unwrap(), "The path is empty.");
        assert_eq!(path_safety_issue(r"C:x", &none()).unwrap(), "'C:x' is not a fully qualified local path.");
    }

    #[test]
    fn rejects_drive_roots() {
        assert_eq!(path_safety_issue(r"C:\", &none()).unwrap(), r"'C:\' is a drive root.");
        assert_eq!(path_safety_issue(r"C:\x\..", &none()).unwrap(), r"'C:\x\..' is a drive root.");
    }

    #[test]
    fn rejects_protected_locations_and_their_parents() {
        let protected = vec![r"C:\Users\me\AppData\Local".to_string()];
        assert_eq!(
            path_safety_issue(r"c:\users\me\appdata\local\", &protected).unwrap(),
            r"'c:\users\me\appdata\local' is a protected location."
        );
        assert_eq!(
            path_safety_issue(r"C:\Users\me", &protected).unwrap(),
            r"'C:\Users\me' contains the protected location 'C:\Users\me\AppData\Local'."
        );
        assert!(path_safety_issue(r"C:\Users\me\AppData\Local\uv\cache", &protected).is_none());
        assert!(path_safety_issue(r"C:\Users\me\AppData\Loc", &protected).is_none());
    }

    #[test]
    fn standard_protected_locations() {
        let protected = protected_paths();
        let profile = win::user_profile();
        assert!(safety_issue(&profile).is_some());
        assert!(safety_issue(&std::env::var("SystemRoot").unwrap()).is_some());
        assert!(safety_issue(&std::env::var("LOCALAPPDATA").unwrap()).is_some());
        let users = Path::new(&profile).parent().unwrap().to_string_lossy().into_owned();
        assert!(protected.iter().any(|p| eq_ignore_case(p, &users)));
        assert!(protected.iter().all(|p| !p.ends_with('\\')));
    }

    #[test]
    fn rejects_junctions() {
        let temp = TempDir::new();
        let target = temp.dir("target");
        let link = temp.path().join("link");
        junction(&link, &target);
        let issue = path_safety_issue(&link.to_string_lossy(), &none()).unwrap();
        assert!(issue.ends_with("is a symbolic link or junction."), "{issue}");
        assert!(path_safety_issue(&target.to_string_lossy(), &none()).is_none());
    }

    #[test]
    fn expands_configured_paths() {
        let profile = std::env::var("USERPROFILE").unwrap();
        assert_eq!(expand_configured_path(" ~/cache "), format!(r"{profile}\cache"));
        assert_eq!(expand_configured_path("~"), profile);
        assert_eq!(expand_configured_path("%USERPROFILE%/x"), format!(r"{profile}\x"));
        assert_eq!(expand_configured_path("~x"), "~x");
    }

    #[test]
    fn measures_without_following_junctions() {
        let temp = TempDir::new();
        temp.file("a.bin", 100);
        temp.file(r"sub\b.bin", 50);
        let outside = TempDir::new();
        outside.file("big.bin", 10_000);
        junction(&temp.path().join("link"), outside.path());

        let size = measure_directory(temp.path());
        assert_eq!(size, Size { bytes: 150, files: 2, unreadable: 0 });
    }

    #[test]
    fn missing_directory_is_unreadable_but_missing_content_is_empty() {
        let temp = TempDir::new();
        let missing = temp.path().join("missing");
        assert_eq!(measure_directory(&missing).unreadable, 1);
        assert_eq!(measure_directory_content(&missing, "*"), Size::default());
    }

    #[test]
    fn measures_matching_content() {
        let temp = TempDir::new();
        temp.file("thumbcache_1.db", 10);
        temp.file("thumbcache_2.db", 20);
        temp.file("iconcache.db", 40);
        temp.file(r"thumbcache_dir\x", 5);
        let size = measure_directory_content(temp.path(), "thumbcache_*");
        assert_eq!(size, Size { bytes: 35, files: 3, unreadable: 0 });
    }

    #[test]
    fn measures_path_sets_of_files_and_folders() {
        let temp = TempDir::new();
        let file = temp.file("single.bin", 7);
        temp.file(r"dir\x.bin", 3);
        let size = measure_path_set(&[file, temp.path().join("dir"), temp.path().join("missing")]);
        assert_eq!(size, Size { bytes: 10, files: 2, unreadable: 0 });
    }

    #[test]
    fn real_folders() {
        let temp = TempDir::new();
        let inner = temp.dir(r"a\b");
        let outside = TempDir::new();
        junction(&temp.path().join("link"), outside.path());
        let linked = outside.dir("x");
        assert!(linked.is_dir());

        assert!(is_real_folder(&inner.to_string_lossy(), &temp.str()));
        assert!(is_real_folder(&temp.str(), &temp.str()));
        assert!(!is_real_folder(&temp.path().join(r"link\x").to_string_lossy(), &temp.str()));
        assert!(!is_real_folder(&temp.path().join("missing").to_string_lossy(), &temp.str()));
        assert!(!is_real_folder(&outside.str(), &temp.str()));
    }
}
