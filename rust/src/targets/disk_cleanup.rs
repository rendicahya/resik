//! Running one of Disk Cleanup's own items, from WindowsCleanup/DiskCleanup.ps1
//! (https://learn.microsoft.com/windows-server/administration/windows-commands/cleanmgr,
//! https://learn.microsoft.com/troubleshoot/windows-server/backup-and-storage/automating-disk-cleanup-tool).
//!
//! Each Disk Cleanup item is a key under
//! HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches.
//!   cleanmgr.exe /sagerun:<n>
//! runs the items whose REG_DWORD StateFlags<nnnn> value is 2 (selected); 0
//! means not selected. Resik picks a slot no item uses yet, so a profile the
//! user saved with /sageset is never changed, sets 2 on the target's items and
//! 0 on every other item, so nothing else is cleaned, and removes every value
//! it wrote afterwards, even when cleanup fails. A target may run several
//! items at once (memory dumps are two items). Disk Cleanup shows a small
//! progress window while it runs. Writing HKLM needs administrator rights, so
//! these targets cannot clean without them. Resik never deletes the items'
//! files itself; it only measures the folders the items name, or the files
//! and folders the target names, before and after.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cleanup::MeasuredCommand;
use crate::filesystem;
use crate::model::{Analysis, CleanContext, CleanOutcome, Detection, Target, TargetMeta};
use crate::native;
use crate::util::{eq_ignore_case, full_path};
use crate::win::{self, RegistryKey};

const VOLUME_CACHES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches";
const ADMINISTRATOR_NEEDED: &str =
    "Needs administrator rights. To clean it, run Resik in a terminal opened with \"Run as administrator\".";

/// One Disk Cleanup item.
#[derive(Clone, Debug, Default)]
pub struct Handler {
    /// The key's name under VolumeCaches, such as "Windows Defender".
    pub name: String,
    /// Its Folder value (expanded), or "".
    pub folder: String,
    pub value_names: Vec<String>,
}

/// Reads the Disk Cleanup items and writes their StateFlags values; tests
/// replace it.
pub trait VolumeCaches: Send + Sync {
    fn handlers(&self) -> Result<Vec<Handler>, String>;
    fn set_flag(&self, handler: &str, slot: u32, value: u32) -> Result<(), String>;
    fn remove_flag(&self, handler: &str, slot: u32) -> Result<(), String>;
}

/// The real VolumeCaches key.
pub struct Registry;

impl VolumeCaches for Registry {
    fn handlers(&self) -> Result<Vec<Handler>, String> {
        let root = RegistryKey::open_local_machine(VOLUME_CACHES, false)?;
        let mut handlers = Vec::new();
        for name in root.subkey_names()? {
            let key = RegistryKey::open_local_machine(&format!(r"{VOLUME_CACHES}\{name}"), false)?;
            handlers.push(Handler {
                folder: key.string_value("Folder").unwrap_or_default(),
                value_names: key.value_names()?,
                name,
            });
        }
        Ok(handlers)
    }

    fn set_flag(&self, handler: &str, slot: u32, value: u32) -> Result<(), String> {
        let name = slot_name(slot);
        RegistryKey::open_local_machine(&format!(r"{VOLUME_CACHES}\{handler}"), true)
            .and_then(|key| key.set_dword(&name, value))
            .map_err(|e| format!(r"Could not set {name} on HKLM\{VOLUME_CACHES}\{handler}: {e}"))
    }

    fn remove_flag(&self, handler: &str, slot: u32) -> Result<(), String> {
        let name = slot_name(slot);
        RegistryKey::open_local_machine(&format!(r"{VOLUME_CACHES}\{handler}"), true)
            .and_then(|key| key.delete_value(&name))
    }
}

pub fn slot_name(slot: u32) -> String {
    format!("StateFlags{slot:04}")
}

/// The first slot from 6100 to 6199 that no Disk Cleanup item uses.
pub fn free_slot(handlers: &[Handler]) -> Option<u32> {
    (6100..=6199).find(|&slot| {
        let name = slot_name(slot);
        !handlers.iter().any(|h| h.value_names.iter().any(|v| eq_ignore_case(v, &name)))
    })
}

/// The folders an item cleans, from its Folder value ("a|b"). Only real
/// folders that are `root` or inside it are kept; they are measured, never
/// deleted by Resik.
pub fn handler_folders(handler: &Handler, root: &str) -> Vec<String> {
    let protected = filesystem::protected_paths();
    let mut folders = Vec::new();
    for entry in handler.folder.split('|') {
        if entry.trim().is_empty() {
            continue;
        }
        let path = filesystem::expand_configured_path(entry);
        if filesystem::path_safety_issue(&path, &protected).is_some() {
            continue;
        }
        let Some(full) = full_path(&path) else { continue };
        let full = full.trim_end_matches('\\').to_string();
        if filesystem::is_real_folder(&full, root) {
            folders.push(full);
        }
    }
    folders
}

type PathFn = Box<dyn Fn() -> String + Send + Sync>;
type PathsFn = Box<dyn Fn() -> Vec<String> + Send + Sync>;

/// A target that runs Disk Cleanup items. The fields marked "tests" are
/// `None` outside tests.
pub struct DiskCleanupTarget {
    pub(super) meta: TargetMeta,
    /// The items' key names.
    pub(super) names: &'static [&'static str],
    /// Names the items in messages ("Disk Cleanup has no <label> item.").
    pub(super) label: &'static str,
    /// When set, the items' folders inside this folder are measured.
    pub(super) root: Option<PathFn>,
    /// Further files and folders to measure.
    pub(super) measure: Option<PathsFn>,
    pub(super) empty_details: &'static str,
    /// Set for items whose files Windows does not list: no estimate, and
    /// this explanation instead.
    pub(super) unmeasured_details: Option<&'static str>,
    /// Tests.
    pub(super) administrator: Option<bool>,
    /// Tests.
    pub(super) cleanmgr: Option<PathBuf>,
    /// Tests.
    pub(super) caches: Option<Box<dyn VolumeCaches>>,
    /// Tests: runs cleanmgr.exe instead of `native::run`.
    pub(super) run: Option<Box<native::Runner>>,
}

impl DiskCleanupTarget {
    pub(super) fn new(meta: TargetMeta, names: &'static [&'static str], label: &'static str) -> Self {
        DiskCleanupTarget {
            meta,
            names,
            label,
            root: None,
            measure: None,
            empty_details: "",
            unmeasured_details: None,
            administrator: None,
            cleanmgr: None,
            caches: None,
            run: None,
        }
    }

    fn is_administrator(&self) -> bool {
        self.administrator.unwrap_or_else(win::is_administrator)
    }

    fn cleanmgr(&self) -> PathBuf {
        self.cleanmgr.clone().unwrap_or_else(|| Path::new(&win::system_folder()).join("cleanmgr.exe"))
    }

    /// The target's items, and all items.
    fn handlers(&self) -> Result<(Vec<Handler>, Vec<Handler>), String> {
        let all = match &self.caches {
            Some(caches) => caches.handlers()?,
            None => Registry.handlers()?,
        };
        let items = all.iter().filter(|h| self.names.iter().any(|n| eq_ignore_case(n, &h.name))).cloned().collect();
        Ok((items, all))
    }

    fn caches(&self) -> &dyn VolumeCaches {
        self.caches.as_deref().unwrap_or(&Registry)
    }

    /// What the target measures: the items' real folders inside `root`
    /// (when set), plus `measure`.
    fn measure_paths(&self, items: &[Handler]) -> Vec<String> {
        let mut paths = Vec::new();
        if let Some(root) = &self.root {
            let root = root();
            for item in items {
                paths.extend(handler_folders(item, &root));
            }
        }
        if let Some(measure) = &self.measure {
            paths.extend(measure());
        }
        paths
    }
}

impl Target for DiskCleanupTarget {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    /// Available when cleanmgr.exe exists and Disk Cleanup has at least one
    /// of the items.
    fn detect(&self) -> Result<Detection, String> {
        let cleanmgr = self.cleanmgr();
        if !cleanmgr.is_file() {
            return Ok(Detection::missing(&format!("cleanmgr.exe was not found at {}.", cleanmgr.display())));
        }
        if self.handlers()?.0.is_empty() {
            return Ok(Detection::missing(&format!("Disk Cleanup has no {} item.", self.label)));
        }
        Ok(Detection { available: true, details: cleanmgr.to_string_lossy().into_owned() })
    }

    /// Measures the items' folders and the target's paths; changes nothing.
    fn analyze(&self) -> Result<Analysis, String> {
        if !self.is_administrator() {
            return Ok(Analysis { estimated_bytes: None, details: ADMINISTRATOR_NEEDED.to_string() });
        }
        if let Some(details) = self.unmeasured_details {
            return Ok(Analysis { estimated_bytes: None, details: details.to_string() });
        }
        let (items, _) = self.handlers()?;
        let paths = self.measure_paths(&items);
        let empty = Analysis { estimated_bytes: Some(0), details: self.empty_details.to_string() };
        if paths.is_empty() {
            return Ok(empty);
        }
        let size = filesystem::measure_path_set(&paths.iter().map(PathBuf::from).collect::<Vec<_>>());
        if size.files == 0 && size.unreadable == 0 {
            return Ok(empty);
        }
        let estimate = (size.unreadable == 0).then_some(size.bytes);
        let place = if paths.len() <= 3 { paths.join(", ") } else { format!("{} places", paths.len()) };
        let mut details = format!("{} file(s) in {place}; Disk Cleanup decides which of them to delete", size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: estimate, details })
    }

    /// Without administrator rights the target is report-only, with the
    /// reason in its analysis, instead of failing during cleanup.
    fn can_clean(&self) -> bool {
        self.is_administrator()
    }

    /// Runs only the target's items and measures what they removed.
    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        if !self.is_administrator() {
            return Ok(CleanOutcome::skipped("Needs administrator rights; nothing was changed."));
        }
        let cleanmgr = self.cleanmgr();
        if !cleanmgr.is_file() {
            return Err(format!("cleanmgr.exe was not found at {}.", cleanmgr.display()));
        }
        let (items, all) = self.handlers()?;
        if items.is_empty() {
            return Ok(CleanOutcome::skipped(&format!("Disk Cleanup has no {} item.", self.label)));
        }
        let Some(slot) = free_slot(&all) else {
            return Ok(CleanOutcome::skipped("Disk Cleanup slots 6100 to 6199 are all in use; nothing was changed."));
        };

        let folders: Vec<PathBuf> = self.measure_paths(&items).into_iter().map(PathBuf::from).collect();
        let caches = self.caches();
        let mut written: Vec<&str> = Vec::new();
        let select_and_run = || -> Result<CleanOutcome, String> {
            for handler in &all {
                let selected = items.iter().any(|i| i.name == handler.name);
                caches.set_flag(&handler.name, slot, if selected { 2 } else { 0 })?;
                written.push(&handler.name);
            }
            let argument = format!("/sagerun:{slot}");
            let arguments = [argument.as_str()];
            let mut command = MeasuredCommand::new(&cleanmgr, &arguments);
            command.measure_paths = folders;
            command.free_space_path =
                Some(format!(r"{}\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string())));
            command.timeout = Duration::from_secs(1800);
            command.runner = self.run.as_deref();
            Ok(command.run())
        };
        let outcome = select_and_run();
        // Every value written is removed, even when one removal fails.
        for handler in written {
            if let Err(error) = caches.remove_flag(handler, slot) {
                eprintln!("WARNING: Could not remove {} from {handler}: {error}", slot_name(slot));
            }
        }
        outcome
    }
}

#[cfg(test)]
pub mod testing {
    //! A fake VolumeCaches key that records what would be written.

    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub struct FakeState {
        pub handlers: Vec<Handler>,
        /// "<name>=<value>@<slot>".
        pub written: Vec<String>,
        /// "<name>@<slot>".
        pub removed: Vec<String>,
        /// Setting a value on this item fails.
        pub fail_on: Option<String>,
    }

    #[derive(Clone, Default)]
    pub struct FakeCaches(pub Arc<Mutex<FakeState>>);

    impl FakeCaches {
        pub fn new(handlers: Vec<Handler>) -> Self {
            FakeCaches(Arc::new(Mutex::new(FakeState { handlers, ..FakeState::default() })))
        }

        pub fn written(&self) -> Vec<String> {
            self.0.lock().unwrap().written.clone()
        }

        pub fn removed(&self) -> Vec<String> {
            self.0.lock().unwrap().removed.clone()
        }
    }

    impl VolumeCaches for FakeCaches {
        fn handlers(&self) -> Result<Vec<Handler>, String> {
            Ok(self.0.lock().unwrap().handlers.clone())
        }

        fn set_flag(&self, handler: &str, slot: u32, value: u32) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            if state.fail_on.as_deref() == Some(handler) {
                return Err("denied".to_string());
            }
            state.written.push(format!("{handler}={value}@{slot}"));
            Ok(())
        }

        fn remove_flag(&self, handler: &str, slot: u32) -> Result<(), String> {
            self.0.lock().unwrap().removed.push(format!("{handler}@{slot}"));
            Ok(())
        }
    }

    pub fn handler(name: &str, folder: &str, value_names: &[&str]) -> Handler {
        Handler {
            name: name.to_string(),
            folder: folder.to_string(),
            value_names: value_names.iter().map(|v| v.to_string()).collect(),
        }
    }

    /// The items the memory dump and Windows setup targets use, plus one
    /// they must leave alone; `windows` stands for %WINDIR%.
    pub fn several_items(windows: &str) -> Vec<Handler> {
        vec![
            handler("Temporary Files", "", &[]),
            handler("System error memory dump files", windows, &[]),
            handler("System error minidump files", &format!(r"{windows}\Minidump"), &[]),
            handler("Previous Installations", "", &[]),
            handler("Temporary Setup Files", "", &[]),
            handler("Windows Upgrade Log Files", "", &[]),
        ]
    }

    /// The "<name>=2@<slot>" entries: the items that were selected.
    pub fn selected(written: &[String]) -> Vec<String> {
        written.iter().filter(|w| w.contains("=2@")).map(|w| w.split('=').next().unwrap().to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::handler;
    use super::*;

    #[test]
    fn uses_a_slot_no_item_has() {
        let handlers = vec![handler("Temporary Files", "", &["StateFlags6100"]), handler("Windows Defender", "", &[])];
        assert_eq!(free_slot(&handlers), Some(6101));
        let names: Vec<String> = (6100..=6199).map(slot_name).collect();
        let full = Handler { value_names: names, ..Handler::default() };
        assert_eq!(free_slot(&[full]), None);
    }

    #[test]
    fn reads_the_real_disk_cleanup_items() {
        // Read-only: the registry cannot be written in tests (see win.rs).
        // Windows Server without Desktop Experience may have no such key.
        if let Ok(handlers) = Registry.handlers() {
            assert!(handlers.iter().all(|h| !h.name.is_empty()));
        }
        assert!(Registry.set_flag("Temporary Files", 6199, 0).is_err());
        assert!(Registry.remove_flag("Temporary Files", 6199).is_err());
    }
}
