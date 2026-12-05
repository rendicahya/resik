//! Deleting files that Resik itself has to remove, for targets whose tool has
//! no cleanup command.
//!
//! Trees are walked deepest folders first, and a symbolic link or junction is
//! removed as a link (RemoveDirectory or DeleteFile on the link itself)
//! without being entered. Attributes are never changed on links, because
//! SetFileAttributes follows them.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::filesystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY, is_reparse, path_safety_issue};
use crate::util::{full_path, io_reason, starts_with_ignore_case, wildcard_match};

/// Clears the read-only attribute of a file or folder that is not a link.
fn clear_read_only(path: &Path, metadata: &fs::Metadata) -> std::io::Result<()> {
    if metadata.file_attributes() & FILE_ATTRIBUTE_READONLY != 0 {
        let mut permissions = metadata.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// Removes a link itself, never what it points to.
fn remove_link(path: &Path, metadata: &fs::Metadata) -> std::io::Result<()> {
    if metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

fn describe(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {}", path.display(), io_reason(error))
}

#[derive(Debug, Default)]
pub struct TreeRemoval {
    /// Whether the folder itself is gone.
    pub removed: bool,
    /// One line per item that could not be deleted.
    pub errors: Vec<String>,
}

/// Deletes a folder and everything in it without following links.
///
/// `path` must pass the safety check, must not itself be a link, and must be
/// strictly inside `scope`. Items that cannot be deleted (in use, access
/// denied) are skipped and reported; the rest are still deleted. `Err` means
/// nothing was attempted.
pub fn remove_directory_tree(path: &str, scope: &str, protected: &[String]) -> Result<TreeRemoval, String> {
    if let Some(issue) = path_safety_issue(path, protected) {
        return Err(format!("Refusing to delete: {issue}"));
    }
    if let Some(issue) = path_safety_issue(scope, protected) {
        return Err(format!("Refusing to delete inside '{scope}': {issue}"));
    }
    let full = full_path(path).ok_or_else(|| format!("Refusing to delete: '{path}' is invalid."))?;
    let scope_full = full_path(scope).ok_or_else(|| format!("Refusing to delete inside '{scope}': it is invalid."))?;
    if !starts_with_ignore_case(&full, &format!("{scope_full}\\")) {
        return Err(format!("Refusing to delete '{full}': it is not inside '{scope_full}'."));
    }

    let root = PathBuf::from(&full);
    if !root.is_dir() {
        return Ok(TreeRemoval { removed: true, errors: Vec::new() });
    }

    let mut errors: Vec<String> = Vec::new();
    // Each folder is visited twice: first to delete or queue its children,
    // then, after they are gone, to delete the folder itself.
    let mut stack: Vec<(PathBuf, bool)> = vec![(root.clone(), false)];
    while let Some((directory, expanded)) = stack.pop() {
        if expanded {
            let result = fs::symlink_metadata(&directory)
                .and_then(|m| clear_read_only(&directory, &m))
                .and_then(|_| fs::remove_dir(&directory));
            if let Err(error) = result {
                // A folder that still holds an item reported above is not
                // reported again.
                let still_has_items = fs::read_dir(&directory).map(|mut e| e.next().is_some()).unwrap_or(false);
                if !(still_has_items && !errors.is_empty()) {
                    errors.push(describe(&directory, &error));
                }
            }
            continue;
        }

        stack.push((directory.clone(), true));
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                errors.push(describe(&directory, &error));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    errors.push(describe(&directory, &error));
                    continue;
                }
            };
            let child = entry.path();
            let result = entry.metadata().and_then(|metadata| {
                if is_reparse(&metadata) {
                    remove_link(&child, &metadata)
                } else if metadata.is_dir() {
                    stack.push((child.clone(), false));
                    Ok(())
                } else {
                    clear_read_only(&child, &metadata)?;
                    fs::remove_file(&child)
                }
            });
            if let Err(error) = result {
                errors.push(describe(&child, &error));
            }
        }
    }

    Ok(TreeRemoval { removed: !root.exists(), errors })
}

/// Deletes the items directly inside a folder whose names match `filter`,
/// and everything under them, without following links. The folder itself is
/// kept. Returns one line per item that could not be deleted.
pub fn remove_directory_content(path: &str, filter: &str, protected: &[String]) -> Result<Vec<String>, String> {
    if let Some(issue) = path_safety_issue(path, protected) {
        return Err(format!("Refusing to delete: {issue}"));
    }
    let full = full_path(path).ok_or_else(|| format!("Refusing to delete: '{path}' is invalid."))?;
    let root = PathBuf::from(&full);
    if !root.is_dir() {
        return Ok(Vec::new());
    }

    let entries = fs::read_dir(&root).map_err(|e| describe(&root, &e))?;
    let mut errors = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                errors.push(describe(&root, &error));
                continue;
            }
        };
        if !wildcard_match(filter, &entry.file_name().to_string_lossy()) {
            continue;
        }
        let child = entry.path();
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                errors.push(describe(&child, &error));
                continue;
            }
        };
        let result = if is_reparse(&metadata) {
            remove_link(&child, &metadata)
        } else if metadata.is_dir() {
            match remove_directory_tree(&child.to_string_lossy(), &full, protected) {
                Ok(tree) => {
                    errors.extend(tree.errors);
                    Ok(())
                }
                Err(refusal) => {
                    errors.push(refusal);
                    Ok(())
                }
            }
        } else {
            clear_read_only(&child, &metadata).and_then(|_| fs::remove_file(&child))
        };
        if let Err(error) = result {
            errors.push(describe(&child, &error));
        }
    }
    Ok(errors)
}

#[derive(Clone, Debug)]
pub struct AgedFile {
    pub path: PathBuf,
    pub len: u64,
}

#[derive(Debug, Default)]
pub struct AgedFiles {
    pub files: Vec<AgedFile>,
    pub bytes: u64,
    /// Folders that could not be listed.
    pub unreadable: u64,
}

/// Finds the files in a folder whose last-write and creation times are both
/// before `before` and whose names match one of `include`. With `recurse`,
/// subfolders are searched too, but links are neither entered nor returned.
pub fn find_aged_files(path: &Path, before: SystemTime, include: &[String], recurse: bool) -> AgedFiles {
    let mut found = AgedFiles::default();
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !is_reparse(&metadata) => {}
        _ => return found,
    }
    let mut pending = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            found.unreadable += 1;
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else { continue };
            if is_reparse(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                if recurse {
                    pending.push(entry.path());
                }
                continue;
            }
            let older = |time: std::io::Result<SystemTime>| time.map(|t| t < before).unwrap_or(false);
            if !older(metadata.modified()) || !older(metadata.created()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !include.iter().any(|pattern| wildcard_match(pattern, &name)) {
                continue;
            }
            found.bytes += metadata.len();
            found.files.push(AgedFile { path: entry.path(), len: metadata.len() });
        }
    }
    found
}

#[derive(Debug, Default)]
pub struct AgedRemoval {
    pub errors: Vec<String>,
    pub removed_bytes: u64,
    pub removed_files: u64,
}

/// Deletes files found by `find_aged_files`, one by one. Each file must be
/// strictly inside `scope` and must not be a link. Only single files are
/// deleted, so a protected folder such as TEMP may be the scope when the
/// caller leaves it out of `protected`.
pub fn remove_aged_files(files: &[AgedFile], scope: &str, protected: &[String]) -> Result<AgedRemoval, String> {
    if let Some(issue) = path_safety_issue(scope, protected) {
        return Err(format!("Refusing to delete inside '{scope}': {issue}"));
    }
    let scope_full = full_path(scope).ok_or_else(|| format!("Refusing to delete inside '{scope}': it is invalid."))?;

    let mut removal = AgedRemoval::default();
    for file in files {
        let full = full_path(&file.path.to_string_lossy()).unwrap_or_default();
        if !starts_with_ignore_case(&full, &format!("{scope_full}\\")) {
            removal.errors.push(format!("{full}: not inside {scope_full}"));
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&full) else { continue };
        if is_reparse(&metadata) || metadata.is_dir() {
            continue;
        }
        let path = Path::new(&full);
        match clear_read_only(path, &metadata).and_then(|_| fs::remove_file(path)) {
            Ok(()) => {
                removal.removed_bytes += metadata.len();
                removal.removed_files += 1;
            }
            Err(error) => removal.errors.push(format!("{full}: {}", io_reason(&error))),
        }
    }
    Ok(removal)
}

/// Removes empty subfolders of `path` created before `before`, deepest
/// first, so a tree of empty folders goes entirely. `path` itself is kept,
/// links are neither entered nor removed, and a folder that cannot be removed
/// is left alone. Returns the number of folders removed.
pub fn remove_empty_folders(path: &str, before: SystemTime, protected: &[String]) -> Result<u64, String> {
    if let Some(issue) = path_safety_issue(path, protected) {
        return Err(format!("Refusing to delete: {issue}"));
    }
    let root = PathBuf::from(full_path(path).unwrap_or_default());
    match fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.is_dir() && !is_reparse(&metadata) => {}
        _ => return Ok(0),
    }

    // Collect folders top-down, then visit them in reverse (deepest first).
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut pending = vec![root];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else { continue };
            if metadata.is_dir() && !is_reparse(&metadata) {
                ordered.push(entry.path());
                pending.push(entry.path());
            }
        }
    }
    let mut removed = 0;
    for directory in ordered.iter().rev() {
        let Ok(metadata) = fs::symlink_metadata(directory) else { continue };
        if is_reparse(&metadata) || metadata.created().map(|t| t >= before).unwrap_or(true) {
            continue;
        }
        let empty = fs::read_dir(directory).map(|mut e| e.next().is_none()).unwrap_or(false);
        if empty && fs::remove_dir(directory).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, junction};
    use std::time::Duration;

    fn none() -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn removes_a_tree_but_not_what_a_junction_points_to() {
        let temp = TempDir::new();
        temp.file(r"victim\a.txt", 3);
        temp.file(r"victim\sub\b.txt", 3);
        let read_only = temp.file(r"victim\sub\ro.txt", 1);
        let mut permissions = fs::metadata(&read_only).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&read_only, permissions).unwrap();
        let outside = TempDir::new();
        let kept = outside.file("keep.txt", 5);
        junction(&temp.path().join(r"victim\sub\link"), outside.path());

        let victim = temp.path().join("victim");
        let result = remove_directory_tree(&victim.to_string_lossy(), &temp.str(), &none()).unwrap();
        assert!(result.removed, "{:?}", result.errors);
        assert!(result.errors.is_empty());
        assert!(!victim.exists());
        assert!(kept.exists());
    }

    #[test]
    fn tree_removal_refuses_paths_outside_scope_and_links() {
        let temp = TempDir::new();
        let other = TempDir::new();
        let target = other.dir("x");
        let error = remove_directory_tree(&target.to_string_lossy(), &temp.str(), &none()).unwrap_err();
        assert!(error.contains("it is not inside"), "{error}");
        assert!(target.exists());

        let error = remove_directory_tree(&temp.str(), &temp.str(), &none()).unwrap_err();
        assert!(error.contains("not inside"), "{error}");

        let link = temp.path().join("link");
        junction(&link, other.path());
        let error = remove_directory_tree(&link.to_string_lossy(), &temp.str(), &none()).unwrap_err();
        assert!(error.contains("symbolic link or junction"), "{error}");
        assert!(target.exists());

        let error = remove_directory_tree(r"C:\", &temp.str(), &none()).unwrap_err();
        assert!(error.contains("drive root"), "{error}");
    }

    #[test]
    fn missing_tree_counts_as_removed() {
        let temp = TempDir::new();
        let missing = temp.path().join("missing");
        assert!(remove_directory_tree(&missing.to_string_lossy(), &temp.str(), &none()).unwrap().removed);
    }

    #[test]
    fn reports_files_in_use() {
        let temp = TempDir::new();
        let locked = temp.file(r"tree\locked.bin", 1);
        temp.file(r"tree\free.bin", 1);
        let handle = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap()
        };
        let tree = temp.path().join("tree");
        let result = remove_directory_tree(&tree.to_string_lossy(), &temp.str(), &none()).unwrap();
        drop(handle);
        assert!(!result.removed);
        assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
        assert!(result.errors[0].contains("locked.bin"));
        assert!(!temp.path().join(r"tree\free.bin").exists());
    }

    #[test]
    fn empties_matching_content_and_keeps_the_folder() {
        let temp = TempDir::new();
        temp.file("thumbcache_1.db", 1);
        temp.file(r"thumbcache_dir\x", 1);
        let other = temp.file("iconcache.db", 1);
        let outside = TempDir::new();
        let kept = outside.file("keep.txt", 1);
        junction(&temp.path().join("thumbcache_link"), outside.path());

        let errors = remove_directory_content(&temp.str(), "thumbcache_*", &none()).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(temp.path().exists());
        assert!(other.exists());
        assert!(kept.exists());
        assert!(!temp.path().join("thumbcache_1.db").exists());
        assert!(!temp.path().join("thumbcache_dir").exists());
        assert!(!temp.path().join("thumbcache_link").exists());
    }

    #[test]
    fn content_removal_checks_the_path() {
        let protected = vec![r"C:\Windows".to_string()];
        assert!(remove_directory_content(r"C:\Windows", "*", &protected).unwrap_err().contains("protected"));
    }

    #[test]
    fn finds_and_removes_old_files_only() {
        let temp = TempDir::new();
        let old = temp.file("old.log", 10);
        let nested = temp.file(r"sub\nested.log", 10);
        let other = temp.file("old.txt", 10);
        let now = SystemTime::now() + Duration::from_secs(60);

        let found = find_aged_files(temp.path(), now, &["*.log".to_string()], false);
        assert_eq!(found.files.len(), 1);
        let found = find_aged_files(temp.path(), now, &["*.log".to_string()], true);
        assert_eq!((found.files.len(), found.bytes), (2, 20));
        let past = SystemTime::now() - Duration::from_secs(3600);
        assert!(find_aged_files(temp.path(), past, &["*".to_string()], true).files.is_empty());

        let removal = remove_aged_files(&found.files, &temp.str(), &none()).unwrap();
        assert_eq!((removal.removed_files, removal.removed_bytes), (2, 20));
        assert!(!old.exists() && !nested.exists() && other.exists());
    }

    #[test]
    fn aged_removal_rejects_files_outside_scope() {
        let temp = TempDir::new();
        let other = TempDir::new();
        let file = other.file("x.log", 1);
        let removal = remove_aged_files(&[AgedFile { path: file.clone(), len: 1 }], &temp.str(), &none()).unwrap();
        assert_eq!(removal.errors.len(), 1);
        assert!(file.exists());
    }

    #[test]
    fn removes_old_empty_folders_deepest_first() {
        let temp = TempDir::new();
        temp.dir(r"a\b\c");
        temp.file(r"full\x", 1);
        let now = SystemTime::now() + Duration::from_secs(60);
        let removed = remove_empty_folders(&temp.str(), now, &none()).unwrap();
        assert_eq!(removed, 3);
        assert!(temp.path().exists() && temp.path().join("full").exists());
    }
}
