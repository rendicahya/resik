//! Helpers for tests: temporary folders and junctions.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A folder under %TEMP% that is deleted when dropped.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("resik-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        // The full path, so tests compare like the code under test.
        let path = PathBuf::from(crate::util::full_path(&path.to_string_lossy()).unwrap());
        TempDir { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn str(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    /// Creates a file with `size` bytes at a relative path, making folders.
    pub fn file(&self, relative: &str, size: usize) -> PathBuf {
        let path = self.path.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; size]).unwrap();
        path
    }

    pub fn dir(&self, relative: &str) -> PathBuf {
        let path = self.path.join(relative);
        fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // remove_dir_all removes junctions without following them.
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Sets the creation and last-write times of a file or folder `days` days
/// back (negative for the future).
pub fn set_age(path: &Path, days: i64) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    use std::time::{Duration, SystemTime};
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // needed to open a folder
    let now = SystemTime::now();
    let offset = Duration::from_secs(days.unsigned_abs() * 86_400);
    let time = if days >= 0 { now - offset } else { now + offset };
    let file = fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    file.set_times(fs::FileTimes::new().set_created(time).set_modified(time)).unwrap();
}

/// Creates a directory junction `link` pointing at `target` (no privileges
/// needed, unlike symbolic links).
pub fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}
