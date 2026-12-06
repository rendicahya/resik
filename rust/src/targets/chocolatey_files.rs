//! Chocolatey file targets, from DeveloperCleanup/ChocolateyFiles.ps1: what
//! Chocolatey leaves behind and has no command for ("choco optimize" and the
//! Package Reducer need a licensed edition).
//!
//!   choco-downloads   <temp>\chocolatey: installers Chocolatey downloaded and
//!                     unpacked. No administrator rights needed; %WINDIR%\Temp\
//!                     chocolatey is included only with them. Chocolatey's
//!                     cacheLocation setting replaces this folder; a folder the
//!                     user chose could hold other files, so it is report-only.
//!   choco-logs        rotated logs in <root>\logs (chocolatey.<n>.log and
//!                     choco.summary.<n>.log, 10 MB each); current logs are kept
//!   choco-leftovers   <root>\lib-bad (packages whose install failed), <root>\
//!                     lib-bkp (backups kept when an upgrade was interrupted),
//!                     <root>\.chocolatey\<id>.<version> records of packages or
//!                     versions that are no longer installed, and the *.old
//!                     files Chocolatey leaves when it upgrades itself
//!   choco-shims       shims in <root>\bin whose program no longer exists
//!   choco-installers  installers and archives inside <root>\lib\<id>\tools that
//!                     the package's install script already used
//!
//! Everything in <root> needs administrator rights: without them those targets
//! are report-only, like windows-update. Nothing is deleted while choco.exe runs.
//! Verified against Chocolatey CLI 2.7.3 as installed, its source (logging,
//! package information, failed-package and backup folders, shims), and the
//! Package Reducer documentation (file types, .SkipReducer).
//!
//! Deliberately kept, because Chocolatey uses them later: *.ignore files (read
//! when a package's shims are removed, or it would delete another package's
//! shim), <name>.zip.txt lists (Uninstall-ChocolateyZipPackage reads them to know
//! what to delete), chocolatey.config.backup (restored when the configuration is
//! corrupt), and the .nupkg of each installed package. License and readme files
//! are kept too.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::chocolatey::GROUP;
use super::{Env, app_cache};
use crate::cleanup;
use crate::deletion::{self, AgedFile};
use crate::filesystem::{self, Size};
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Status, Target, TargetMeta};
use crate::native::{RunStatus, Tools};
use crate::util::{eq_ignore_case, starts_with_ignore_case, wildcard_match};
use crate::win;

const RUNNING: &str = "Chocolatey is running. Wait until it finishes, then try again. Nothing was removed.";
const NEEDS_ADMINISTRATOR: &str =
    ". Needs administrator rights. To clean it, run Resik in a terminal opened with \"Run as administrator\"";

/// The Package Reducer's file types, without .iso (which can be the product
/// itself) and .exe (which is usually the installed program).
const INSTALLER_EXTENSIONS: [&str; 9] = [".7z", ".zip", ".rar", ".gz", ".tar", ".sfx", ".msi", ".msu", ".msp"];
const INSTALL_HELPERS: [&str; 4] = [
    "Install-ChocolateyInstallPackage",
    "Install-ChocolateyPackage",
    "Install-ChocolateyZipPackage",
    "Get-ChocolateyUnzip",
];

/// The items a target deletes: `content` (folders to empty but keep), `tree`
/// (folders to delete), and `file` (single files).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FileSet {
    pub content: Vec<String>,
    pub tree: Vec<String>,
    pub file: Vec<String>,
    pub note: String,
}

impl FileSet {
    fn files(file: Vec<String>) -> Self {
        FileSet { file, ..FileSet::default() }
    }

    fn all(&self) -> Vec<PathBuf> {
        self.content.iter().chain(&self.tree).chain(&self.file).map(PathBuf::from).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Downloads,
    Logs,
    Leftovers,
    Shims,
    Installers,
}

impl Kind {
    /// What the files are, such as "rotated log(s)".
    fn label(self) -> &'static str {
        match self {
            Kind::Downloads => "the Chocolatey downloads",
            Kind::Logs => "rotated log(s)",
            Kind::Leftovers => "leftover file(s)",
            Kind::Shims => "broken shim(s)",
            Kind::Installers => "used installer(s)",
        }
    }
}

/// The fields other than `meta`, `kind`, `tools`, and `env` are `None`
/// outside tests.
pub struct ChocoFiles {
    meta: TargetMeta,
    kind: Kind,
    pub(super) tools: Tools,
    pub(super) env: Env,
    pub(super) administrator: Option<bool>,
    pub(super) running: Option<bool>,
    pub(super) user_temp: Option<String>,
    pub(super) windows_temp: Option<String>,
    /// The product major version of choco.exe.
    pub(super) major_version: Option<u32>,
    pub(super) is_shim: Option<fn(&Path) -> bool>,
}

fn new(kind: Kind, meta: TargetMeta) -> ChocoFiles {
    ChocoFiles {
        meta: meta.group(GROUP),
        kind,
        tools: Tools::default(),
        env: Env::default(),
        administrator: None,
        running: None,
        user_temp: None,
        windows_temp: None,
        major_version: None,
        is_shim: None,
    }
}

pub fn choco_downloads() -> ChocoFiles {
    new(
        Kind::Downloads,
        TargetMeta::new(
            "choco-downloads",
            "Chocolatey downloads",
            Category::Developer,
            Risk::Low,
            "Deletes installers Chocolatey downloaded and unpacked in %TEMP%\\chocolatey (and, as administrator, in \
             %WINDIR%\\Temp\\chocolatey). Installed packages are not touched.",
        ),
    )
}

pub fn choco_logs() -> ChocoFiles {
    new(
        Kind::Logs,
        TargetMeta::new(
            "choco-logs",
            "Chocolatey old logs",
            Category::Developer,
            Risk::Low,
            "Deletes rotated Chocolatey logs (chocolatey.<n>.log and choco.summary.<n>.log). The current logs are \
             kept. Needs administrator rights.",
        ),
    )
}

pub fn choco_leftovers() -> ChocoFiles {
    new(
        Kind::Leftovers,
        TargetMeta::new(
            "choco-leftovers",
            "Chocolatey leftovers",
            Category::Developer,
            Risk::Medium,
            "Deletes packages whose install failed (lib-bad), backups from interrupted upgrades (lib-bkp), records \
             of package versions that are no longer installed, and *.old files from Chocolatey's own upgrades. You \
             can no longer restore a failed package from them. Needs administrator rights.",
        ),
    )
}

pub fn choco_shims() -> ChocoFiles {
    new(
        Kind::Shims,
        TargetMeta::new(
            "choco-shims",
            "Chocolatey broken shims",
            Category::Developer,
            Risk::Low,
            "Deletes shims in Chocolatey's bin folder whose program no longer exists. Shims that work are kept. \
             Needs administrator rights.",
        ),
    )
}

pub fn choco_installers() -> ChocoFiles {
    new(
        Kind::Installers,
        TargetMeta::new(
            "choco-installers",
            "Chocolatey used installers",
            Category::Developer,
            Risk::Medium,
            "Deletes installers and archives inside installed Chocolatey packages that the package's install script \
             already used. The programs stay installed, but a repair may ask for the installer, and the files \
             return only when the package is installed again. Needs administrator rights.",
        )
        .explicit_only(),
    )
}

/// A version in a form that can be compared: four numbers, then any
/// prerelease label in lower case ("1.2" -> "1.2.0.0"). `None` when `text` is
/// not a version. Chocolatey names a record after the normalized version,
/// which can be written differently from what "choco list" shows.
pub fn normalize_version(text: &str) -> Option<String> {
    let is_label_char = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let mut numbers: Vec<&str> = Vec::new();
    let mut rest = text;
    loop {
        let length = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        if length == 0 {
            return None;
        }
        numbers.push(&rest[..length]);
        rest = &rest[length..];
        if numbers.len() < 4 && rest.starts_with('.') && rest[1..].starts_with(|c: char| c.is_ascii_digit()) {
            rest = &rest[1..];
        } else {
            break;
        }
    }
    let mut label = "";
    if let Some(after) = rest.strip_prefix('-') {
        let length = after.find(|c: char| !is_label_char(c)).unwrap_or(after.len());
        if length == 0 {
            return None;
        }
        label = &rest[..length + 1];
        rest = &after[length..];
    }
    if let Some(metadata) = rest.strip_prefix('+') {
        if metadata.is_empty() || !metadata.chars().all(is_label_char) {
            return None;
        }
        rest = "";
    }
    if !rest.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = numbers
        .iter()
        .map(|n| {
            let trimmed = n.trim_start_matches('0');
            if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() }
        })
        .collect();
    while parts.len() < 4 {
        parts.push("0".to_string());
    }
    Some(format!("{}{}", parts.join("."), label.to_lowercase()))
}

/// `\d+(\.\d+)+(-[0-9A-Za-z.-]+)?` matches all of `text`.
fn is_record_version(text: &str) -> bool {
    let mut rest = text;
    let mut groups = 0;
    loop {
        let length = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        if length == 0 {
            return false;
        }
        rest = &rest[length..];
        if rest.starts_with('.') && rest[1..].starts_with(|c: char| c.is_ascii_digit()) {
            rest = &rest[1..];
            groups += 1;
        } else {
            break;
        }
    }
    if groups == 0 {
        return false;
    }
    match rest.strip_prefix('-') {
        None => rest.is_empty(),
        Some(label) => !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'),
    }
}

/// An installed package from "choco list --limit-output".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub id: String,
    pub version: String,
}

/// True when a .chocolatey\<id>.<version> folder belongs to no installed
/// package version. Anything that cannot be told apart for sure is kept.
/// `lib_folders` are the names of the folders in lib.
pub fn is_record_orphaned(name: &str, packages: &[Package], lib_folders: &[String]) -> bool {
    let looks_like_record = !name.starts_with('.')
        && name.char_indices().any(|(i, c)| c == '.' && i >= 1 && is_record_version(&name[i + 1..]));
    if !looks_like_record {
        return false;
    }
    for installed in packages {
        if !starts_with_ignore_case(name, &format!("{}.", installed.id)) {
            continue;
        }
        let Some(installed_version) = normalize_version(&installed.version) else { return false };
        if normalize_version(&name[installed.id.len() + 1..]).as_deref() == Some(installed_version.as_str()) {
            return false;
        }
    }
    // A package folder Chocolatey does not list may be a broken install.
    for folder in lib_folders {
        let listed = packages.iter().any(|p| eq_ignore_case(&p.id, folder));
        if !listed && starts_with_ignore_case(name, &format!("{folder}.")) {
            return false;
        }
    }
    true
}

/// The program a shim starts, read from its --shimgen-help output, or `None`.
pub fn shim_target_from_help(output: &str) -> Option<String> {
    if !output.to_lowercase().contains("generated by chocolatey's shimgenerator") {
        return None;
    }
    output.lines().find_map(|line| {
        let line = line.trim_start();
        let prefix = "target: '";
        if !line.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            return None;
        }
        let rest = &line[prefix.len()..];
        let end = rest.find('\'')?;
        let (target, after) = (&rest[..end], &rest[end + 1..]);
        let bytes = target.as_bytes();
        let valid = target.len() > 3
            && bytes[0].is_ascii_alphabetic()
            && &target[1..3] == ":\\"
            && !target.contains(['\r', '\n'])
            && after.trim().is_empty();
        valid.then(|| target.to_string())
    })
}

/// True when the version information marks the file as a shim. Only such
/// files are ever run, because any other program would ignore --shimgen-help
/// and simply start.
fn is_chocolatey_shim(path: &Path) -> bool {
    win::file_version(&path.to_string_lossy()).is_some_and(|v| {
        v.file_description.ends_with("- Chocolatey Shim") || v.product_name.ends_with("- Chocolatey Shim")
    })
}

/// .NET's Path.GetExtension: from the last '.', or "" when there is none or
/// it ends the name.
fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(index) if index + 1 < name.len() => &name[index..],
        _ => "",
    }
}

/// The files directly in `folder` that are not links, as (name, path),
/// sorted by name.
fn files_in(folder: &str) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<(String, String)> = entries
        .flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file() && !filesystem::is_reparse(&m)))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().to_string_lossy().into_owned()))
        .collect();
    found.sort_by_key(|(name, _)| name.to_lowercase());
    found
}

/// UTF-16 little-endian text after its byte order mark.
fn utf16_le(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    String::from_utf16_lossy(&pairs.iter().map(|p| u16::from_le_bytes(*p)).collect::<Vec<_>>())
}

/// A script's text, without its comment lines.
fn script_text(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {path}: {}", crate::util::io_reason(&e)))?;
    let text = if let Some(utf16) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16_le(utf16)
    } else {
        let utf8 = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        String::from_utf8_lossy(utf8).into_owned()
    };
    let lines: Vec<&str> = text
        .split("\r\n")
        .flat_map(|l| l.split(['\n', '\r']))
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    Ok(lines.join("\n"))
}

/// True when `text` names one of Chocolatey's install helpers as a word.
fn uses_install_helper(text: &str) -> bool {
    let lower = text.to_lowercase();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    INSTALL_HELPERS.iter().any(|helper| {
        let helper = helper.to_lowercase();
        lower.match_indices(&helper).any(|(start, found)| {
            let before = lower[..start].chars().next_back();
            let after = lower[start + found.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
    })
}

impl ChocoFiles {
    /// Chocolatey's install folder: ChocolateyInstall, else
    /// %ProgramData%\chocolatey.
    fn root(&self) -> String {
        match self.env.var("ChocolateyInstall") {
            Some(configured) if !configured.trim().is_empty() => {
                filesystem::expand_configured_path(&configured).trim_end_matches('\\').to_string()
            }
            _ => super::join(&win::known_folder(&win::FOLDERID_PROGRAM_DATA).unwrap_or_default(), "chocolatey"),
        }
    }

    fn is_administrator(&self) -> bool {
        self.administrator.unwrap_or_else(win::is_administrator)
    }

    /// In any session: another user's install uses the same folders.
    fn is_running(&self) -> bool {
        self.running.unwrap_or_else(|| win::processes().iter().any(|p| eq_ignore_case(&p.exe_name, "choco.exe")))
    }

    fn user_temp(&self) -> String {
        self.user_temp
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().trim_end_matches('\\').to_string())
    }

    fn windows_temp(&self) -> String {
        self.windows_temp
            .clone()
            .unwrap_or_else(|| super::join(&win::known_folder(&win::FOLDERID_WINDOWS).unwrap_or_default(), "Temp"))
    }

    /// A folder is only treated as Chocolatey's when choco.exe and lib are in
    /// it.
    fn is_chocolatey_root(root: &str) -> bool {
        Path::new(root).join("choco.exe").is_file() && Path::new(root).join("lib").is_dir()
    }

    fn checked_root(&self) -> Result<String, String> {
        let root = app_cache::checked_app_root(&self.root(), "Chocolatey")?;
        if !Self::is_chocolatey_root(&root) {
            return Err(format!("Chocolatey was not found in {root}."));
        }
        Ok(root)
    }

    /// A Skipped outcome when the install folder must not be changed now.
    fn refusal(&self) -> Option<CleanOutcome> {
        if !self.is_administrator() {
            return Some(CleanOutcome::skipped("Needs administrator rights; nothing was changed."));
        }
        if self.is_running() {
            return Some(CleanOutcome::skipped(RUNNING));
        }
        None
    }

    // --- choco-downloads ---

    /// The cacheLocation value in chocolatey.config, or "" when it is not
    /// set. "choco config get" is not used: without administrator rights it
    /// stops to ask a question.
    fn cache_setting(&self) -> Result<String, String> {
        let file = super::join(&self.root(), r"config\chocolatey.config");
        if !Path::new(&file).is_file() {
            return Ok(String::new());
        }
        let bytes =
            std::fs::read(&file).map_err(|e| format!("Could not read {file}: {}", crate::util::io_reason(&e)))?;
        let text = match bytes.strip_prefix(&[0xFF, 0xFE]) {
            Some(utf16) => utf16_le(utf16),
            None => String::from_utf8(bytes).map_err(|_| format!("Could not read {file}: it is not UTF-8."))?,
        };
        let document = crate::xml::parse(&text).map_err(|e| format!("Could not read {file}: {e}"))?;
        if document.name != "chocolatey" {
            return Ok(String::new());
        }
        let setting = document
            .children_named("config")
            .flat_map(|config| config.children_named("add"))
            .find(|add| add.has_attribute("key") && add.attribute("key") == "cacheLocation");
        let value = setting.map(|add| add.attribute("value")).unwrap_or("");
        if value.trim().is_empty() {
            return Ok(String::new());
        }
        Ok(filesystem::expand_configured_path(value))
    }

    /// The existing default download folders, after the safety checks.
    fn download_folders(&self) -> Vec<String> {
        let mut bases = vec![self.user_temp()];
        if self.is_administrator() {
            let windows_temp = self.windows_temp();
            if !bases.iter().any(|b| eq_ignore_case(b, &windows_temp)) {
                bases.push(windows_temp);
            }
        }
        bases
            .iter()
            .map(|base| (super::join(base, "chocolatey"), base))
            .filter(|(folder, base)| filesystem::is_real_folder(folder, base))
            .map(|(folder, _)| folder)
            .collect()
    }

    fn downloads_detection(&self) -> Result<Detection, String> {
        let setting = self.cache_setting()?;
        let found: Vec<String> = if setting.is_empty() {
            self.download_folders()
        } else {
            [setting].into_iter().filter(|s| Path::new(s).is_dir()).collect()
        };
        if found.is_empty() {
            return Ok(Detection::missing("No Chocolatey download folder."));
        }
        Ok(Detection { available: true, details: found.join(", ") })
    }

    fn downloads_analysis(&self) -> Result<Analysis, String> {
        let setting = self.cache_setting()?;
        if !setting.is_empty() {
            let size = filesystem::measure_path_set(&[PathBuf::from(&setting)]);
            return Ok(Analysis {
                estimated_bytes: Some(size.bytes),
                details: format!(
                    "{setting} ({} files). Chocolatey's cacheLocation setting moved the downloads here, so Resik \
                     only reports the size; delete them yourself if the folder holds nothing else",
                    size.files
                ),
            });
        }
        Ok(app_cache::folder_analysis(&self.download_folders(), &self.user_temp(), None))
    }

    fn downloads_cleanup(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        if !self.cache_setting()?.is_empty() {
            return Ok(CleanOutcome::skipped(
                "Chocolatey's cacheLocation setting moved the downloads; nothing was removed.",
            ));
        }
        if self.is_running() {
            return Ok(CleanOutcome::skipped(RUNNING));
        }
        app_cache::folder_cleanup(&self.download_folders(), &self.user_temp(), self.kind.label(), None, context, false)
    }

    // --- file sets in the install folder ---

    fn file_set(&self, root: &str) -> Result<FileSet, String> {
        match self.kind {
            Kind::Downloads => Ok(FileSet::default()),
            Kind::Logs => Ok(log_set(root)),
            Kind::Leftovers => Ok(self.leftover_set(root)),
            Kind::Shims => Ok(self.orphan_shim_set(root)),
            Kind::Installers => installer_set(root),
        }
    }

    /// Where the analysis says the files are.
    fn place(&self, root: &str) -> String {
        match self.kind {
            Kind::Logs => super::join(root, "logs"),
            Kind::Shims => super::join(root, "bin"),
            Kind::Installers => super::join(root, "lib"),
            Kind::Downloads | Kind::Leftovers => root.to_string(),
        }
    }

    fn file_analysis(&self, set: &FileSet, label: &str, place: &str) -> Analysis {
        let size = filesystem::measure_path_set(&set.all());
        let mut details = if size.files == 0 {
            format!("No {label} in {place}")
        } else {
            format!("{} {label} in {place}", size.files)
        };
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        if !set.note.is_empty() {
            details.push_str(&format!("; {}", set.note));
        }
        if size.files > 0 && !self.is_administrator() {
            details.push_str(NEEDS_ADMINISTRATOR);
        }
        Analysis { estimated_bytes: Some(size.bytes), details }
    }

    /// The installed packages, or nothing when they cannot be listed
    /// reliably. Before version 2, "choco list" searched the remote sources,
    /// so older versions are not asked.
    fn installed_packages(&self, root: &str) -> Vec<Package> {
        let choco = super::join(root, "choco.exe");
        let major =
            self.major_version.unwrap_or_else(|| win::file_version(&choco).map(|v| v.product_major).unwrap_or(0));
        if major < 2 {
            return Vec::new();
        }
        let run = self.tools.run(Path::new(&choco), &["list", "--limit-output"], Duration::from_secs(120));
        if run.status != RunStatus::Success {
            return Vec::new();
        }
        let packages: Vec<Package> = run
            .stdout
            .lines()
            .filter_map(|line| {
                let (id, version) = line.split_once('|')?;
                let version = version.trim_end();
                let plain = |s: &str| !s.is_empty() && !s.contains(|c: char| c == '|' || c.is_whitespace());
                (plain(id) && plain(version)).then(|| Package { id: id.to_string(), version: version.to_string() })
            })
            .collect();
        // Chocolatey always lists itself; without it the output is not trusted.
        if !packages.iter().any(|p| eq_ignore_case(&p.id, "chocolatey")) {
            return Vec::new();
        }
        packages
    }

    fn leftover_set(&self, root: &str) -> FileSet {
        let content = app_cache::existing_folders(&[super::join(root, "lib-bad"), super::join(root, "lib-bkp")], root);
        let mut records = Vec::new();
        let mut note = String::new();
        let store = super::join(root, ".chocolatey");
        if filesystem::is_real_folder(&store, root) {
            let packages = self.installed_packages(root);
            if packages.is_empty() {
                note =
                    "package records were not checked, because the installed packages could not be listed".to_string();
            } else {
                let lib: Vec<String> = app_cache::subfolders(&super::join(root, "lib"))
                    .iter()
                    .filter_map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
                    .collect();
                let orphaned: Vec<String> = app_cache::subfolders(&store)
                    .into_iter()
                    .filter(|p| {
                        let name =
                            Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        is_record_orphaned(&name, &packages, &lib)
                    })
                    .collect();
                records = app_cache::existing_folders(&orphaned, root);
            }
        }
        FileSet { content, tree: records, file: old_files(root), note }
    }

    fn orphan_shim_set(&self, root: &str) -> FileSet {
        let bin = super::join(root, "bin");
        if !filesystem::is_real_folder(&bin, root) {
            return FileSet::default();
        }
        let is_shim = self.is_shim.unwrap_or(is_chocolatey_shim);
        let mut orphans = Vec::new();
        for (name, path) in files_in(&bin) {
            if !eq_ignore_case(extension(&name), ".exe") || !is_shim(Path::new(&path)) {
                continue;
            }
            let Some(target) = self.shim_target(Path::new(&path)) else { continue };
            // A drive that is not connected says nothing about the program.
            if !win::path_root(&target).is_some_and(|r| Path::new(&r).exists()) {
                continue;
            }
            if !Path::new(&target).exists() {
                orphans.push(path);
            }
        }
        FileSet::files(orphans)
    }

    /// The program a shim starts, or `None`. --shimgen-help only prints it;
    /// the exit code depends on whether the program exists, so it is not
    /// checked.
    fn shim_target(&self, shim: &Path) -> Option<String> {
        let run = self.tools.run(shim, &["--shimgen-help"], Duration::from_secs(15));
        if run.status != RunStatus::Success && run.status != RunStatus::NonZeroExit {
            return None;
        }
        shim_target_from_help(&run.stdout)
    }

    /// Deletes a file set inside Chocolatey's folder and measures the effect.
    /// Every path must be inside `root`; links are never followed. Items that
    /// cannot be deleted are skipped and reported.
    fn file_deletion(set: &FileSet, root: &str, label: &str) -> Result<CleanOutcome, String> {
        let all = set.all();
        if all.is_empty() {
            return Ok(CleanOutcome::skipped(&format!("No {label}; nothing to clean.")));
        }
        let protected = filesystem::protected_paths();
        for folder in set.content.iter().chain(&set.tree) {
            if let Some(issue) = filesystem::path_safety_issue(folder, &protected) {
                return Err(format!("Refusing to clean {label}: {issue}"));
            }
            if !filesystem::is_real_folder(folder, root) {
                return Err(format!("Refusing to clean {label}: {folder} is not a real folder in {root}."));
            }
        }
        for file in &set.file {
            let parent = Path::new(file).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            if !filesystem::is_real_folder(&parent, root) {
                return Err(format!("Refusing to clean {label}: {file} is not in a real folder in {root}."));
            }
        }
        println!("Deleting {label} in {root}");

        let before = filesystem::measure_path_set(&all);
        let free_before = win::free_space(root);
        let mut errors: Vec<String> = Vec::new();
        for folder in &set.content {
            errors.extend(deletion::remove_directory_content(folder, "*", &protected)?);
        }
        for folder in &set.tree {
            errors.extend(deletion::remove_directory_tree(folder, root, &protected)?.errors);
        }
        if !set.file.is_empty() {
            let files: Vec<AgedFile> = set
                .file
                .iter()
                .map(|f| AgedFile { path: PathBuf::from(f), len: std::fs::metadata(f).map(|m| m.len()).unwrap_or(0) })
                .collect();
            errors.extend(deletion::remove_aged_files(&files, root, &protected)?.errors);
        }
        let after: Size = filesystem::measure_path_set(&all);
        let free_after = win::free_space(root);

        let removed_files = before.files.saturating_sub(after.files);
        let mut details = format!("Deleted {removed_files} {label} in {root}");
        let mut status = Status::Success;
        if !errors.is_empty() {
            status = if removed_files > 0 { Status::PartialSuccess } else { Status::Failed };
            details.push_str(&format!("; {} item(s) could not be deleted, for example {}", errors.len(), errors[0]));
        }
        Ok(CleanOutcome {
            status,
            details,
            measured_bytes: cleanup::reduction(&before, &after),
            free_space_change_bytes: cleanup::change(free_before, free_after),
        })
    }
}

fn log_set(root: &str) -> FileSet {
    let logs = super::join(root, "logs");
    if !filesystem::is_real_folder(&logs, root) {
        return FileSet::default();
    }
    let is_rotated = |name: &str| {
        let lower = name.to_lowercase();
        let Some(stem) = lower.strip_suffix(".log") else { return false };
        let number = stem.strip_prefix("chocolatey.").or_else(|| stem.strip_prefix("choco.summary."));
        number.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    };
    FileSet::files(files_in(&logs).into_iter().filter(|(name, _)| is_rotated(name)).map(|(_, path)| path).collect())
}

/// What Chocolatey's setup renames when it upgrades itself. It removes them
/// on a later run, unless that failed.
fn old_files(root: &str) -> Vec<String> {
    let places = [
        (root.to_string(), "choco.exe.old"),
        (super::join(root, "bin"), "*.exe.old"),
        (super::join(root, "helpers"), "Chocolatey.PowerShell.dll.old"),
    ];
    let mut found = Vec::new();
    for (folder, pattern) in places {
        if !filesystem::is_real_folder(&folder, root) {
            continue;
        }
        found.extend(files_in(&folder).into_iter().filter(|(name, _)| wildcard_match(pattern, name)).map(|(_, p)| p));
    }
    found
}

/// The files in one package's tools folder that its install script names and
/// passes to Chocolatey's install helpers, unless another script in the
/// folder (such as chocolateyUninstall.ps1) may need that kind of file.
fn package_installers(package: &str, root: &str) -> Result<Vec<String>, String> {
    let tools = super::join(package, "tools");
    if !filesystem::is_real_folder(&tools, root) {
        return Ok(Vec::new());
    }
    for marker in [".SkipReducer", r"tools\.SkipReducer", ".chocolateyPending"] {
        if Path::new(package).join(marker).exists() {
            return Ok(Vec::new());
        }
    }
    let install = super::join(&tools, "chocolateyInstall.ps1");
    if !Path::new(&install).is_file() {
        return Ok(Vec::new());
    }
    let text = script_text(&install)?;
    if !uses_install_helper(&text) {
        return Ok(Vec::new());
    }

    let files = files_in(&tools);
    let mut other_scripts = Vec::new();
    for (name, path) in &files {
        let is_script = [".ps1", ".psm1"].iter().any(|e| eq_ignore_case(extension(name), e));
        if is_script && !eq_ignore_case(name, "chocolateyInstall.ps1") {
            other_scripts.push(script_text(path)?);
        }
    }
    let other_text = other_scripts.join("\n").to_lowercase();
    let text = text.to_lowercase();
    Ok(files
        .into_iter()
        .filter(|(name, _)| {
            let extension = extension(name).to_lowercase();
            INSTALLER_EXTENSIONS.contains(&extension.as_str())
                && text.contains(&name.to_lowercase())
                && !other_text.contains(&extension)
        })
        .map(|(_, path)| path)
        .collect())
}

fn installer_set(root: &str) -> Result<FileSet, String> {
    let lib = super::join(root, "lib");
    let mut files = Vec::new();
    if filesystem::is_real_folder(&lib, root) {
        for package in app_cache::subfolders(&lib) {
            let name = Path::new(&package).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if eq_ignore_case(&name, "chocolatey") || wildcard_match("*.extension", &name) {
                continue;
            }
            files.extend(package_installers(&package, root)?);
        }
    }
    Ok(FileSet::files(files))
}

impl Target for ChocoFiles {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        if self.kind == Kind::Downloads {
            return self.downloads_detection();
        }
        let root = self.root();
        if !Self::is_chocolatey_root(&root) {
            return Ok(Detection::missing(&format!("Chocolatey was not found in {root}.")));
        }
        Ok(Detection { available: true, details: root })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        if self.kind == Kind::Downloads {
            return self.downloads_analysis();
        }
        let root = self.checked_root()?;
        let set = self.file_set(&root)?;
        Ok(self.file_analysis(&set, self.kind.label(), &self.place(&root)))
    }

    /// choco-downloads is report-only when cacheLocation moved the downloads
    /// (or the configuration cannot be read); the others without
    /// administrator rights.
    fn can_clean(&self) -> bool {
        match self.kind {
            Kind::Downloads => self.cache_setting().is_ok_and(|s| s.is_empty()),
            _ => self.is_administrator(),
        }
    }

    fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
        if self.kind == Kind::Downloads {
            return self.downloads_cleanup(context);
        }
        if let Some(refusal) = self.refusal() {
            return Ok(refusal);
        }
        let root = self.checked_root()?;
        let set = self.file_set(&root)?;
        Self::file_deletion(&set, &root, self.kind.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::TargetResult;
    use crate::native::NativeRun;
    use crate::native::testing::{Calls, calls_with, fake_tools};
    use crate::test_support::{TempDir, junction};
    use std::sync::{Arc, Mutex};

    type List = Arc<Mutex<(RunStatus, String)>>;

    struct Setup {
        dir: TempDir,
        root: PathBuf,
        temp: PathBuf,
        windows_temp: PathBuf,
        list: List,
        offline: char,
        calls: Calls,
        tools: Option<Tools>,
    }

    impl Setup {
        fn new() -> Self {
            let dir = TempDir::new();
            dir.file(r"choco\choco.exe", 10);
            dir.dir(r"choco\lib\chocolatey");
            let root = dir.path().join("choco");
            let temp = dir.dir(r"t\Temp");
            let windows_temp = dir.dir(r"w\Temp");
            let list: List = Arc::new(Mutex::new((RunStatus::Success, "chocolatey|2.7.3\r\nfoo|1.2\r\n".to_string())));
            let offline =
                ['Q', 'R', 'S', 'T', 'U', 'V'].into_iter().find(|d| !Path::new(&format!("{d}:\\")).exists()).unwrap();
            let (listed, shim_root) = (list.clone(), root.clone());
            let (tools, calls) = fake_tools(&[], move |file, arguments| match arguments {
                ["list", "--limit-output"] => {
                    let (status, output) = listed.lock().unwrap().clone();
                    NativeRun::fake(file, arguments, status, "").with_stdout(&output)
                }
                ["--shimgen-help"] => {
                    let name = file.file_name().unwrap().to_string_lossy().into_owned();
                    let target = match name.as_str() {
                        "good.exe" => shim_root.join(r"lib\good\good.exe").to_string_lossy().into_owned(),
                        "broken.exe" => shim_root.join(r"lib\broken\broken.exe").to_string_lossy().into_owned(),
                        "offline.exe" => format!(r"{offline}:\apps\offline.exe"),
                        "odd.exe" => r"..\relative.exe".to_string(),
                        _ => panic!("Only shims may be run."),
                    };
                    NativeRun::fake(file, arguments, RunStatus::Success, "").with_stdout(&format!(
                        "This is a shim, generated by Chocolatey's ShimGenerator (shimgen).\r\n Target: '{target}'\r\n \
                         Target exists: 'x'\r\n"
                    ))
                }
                _ => panic!("unexpected command {arguments:?}"),
            });
            Setup { dir, root, temp, windows_temp, list, offline, calls, tools: Some(tools) }
        }

        fn target(&mut self, make: fn() -> ChocoFiles) -> ChocoFiles {
            let root = self.root.to_string_lossy().into_owned();
            ChocoFiles {
                tools: self.tools.take().unwrap_or_default(),
                env: Env::fake(&[("ChocolateyInstall", &root)]),
                administrator: Some(true),
                running: Some(false),
                user_temp: Some(self.temp.to_string_lossy().into_owned()),
                windows_temp: Some(self.windows_temp.to_string_lossy().into_owned()),
                major_version: Some(2),
                is_shim: Some(|path| path.file_name().is_some_and(|n| n != "program.exe")),
                ..make()
            }
        }

        fn file(&self, relative: &str, size: usize) -> PathBuf {
            self.dir.file(&format!(r"choco\{relative}"), size)
        }

        fn text(&self, relative: &str, text: &str) {
            let path = self.root.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    const ROOT_TARGETS: [fn() -> ChocoFiles; 4] = [choco_logs, choco_leftovers, choco_shims, choco_installers];

    fn clean(target: &ChocoFiles) -> TargetResult {
        clean_target(target, None, CleanContext::default())
    }

    #[test]
    fn are_not_detected_without_chocolatey() {
        for make in [choco_logs, choco_leftovers, choco_shims, choco_installers, choco_downloads] {
            let mut setup = Setup::new();
            setup.root = setup.dir.path().join("missing-choco");
            let result = analyze_target(&setup.target(make));
            assert_eq!(result.status, Status::Skipped, "{}", result.target_id);
            assert!(result.message.starts_with("Not detected:"), "{}", result.message);
        }
    }

    #[test]
    fn have_no_clean_without_administrator_rights() {
        for make in ROOT_TARGETS {
            let mut setup = Setup::new();
            let target = ChocoFiles { administrator: Some(false), ..setup.target(make) };
            assert!(!target.can_clean(), "{}", target.meta.id);
        }
    }

    #[test]
    fn delete_nothing_while_chocolatey_runs_or_rights_are_gone() {
        for make in ROOT_TARGETS {
            let mut setup = Setup::new();
            let log = setup.file(r"logs\chocolatey.1.log", 100);
            let bad = setup.file(r"lib-bad\x\1.0\x.nupkg", 100);
            let target = ChocoFiles { running: Some(true), ..setup.target(make) };
            let result = clean(&target);
            assert_eq!(result.status, Status::Skipped);
            assert!(result.message.starts_with("Chocolatey is running"), "{}", result.message);
            let target = ChocoFiles { administrator: Some(false), ..target };
            // The target was built with rights that are gone by the time it cleans.
            let refused = target.clean(&CleanContext::default()).unwrap();
            assert_eq!(refused.details, "Needs administrator rights; nothing was changed.");
            assert!(log.exists() && bad.exists());
        }
    }

    #[test]
    fn share_one_picker_group_and_only_choco_installers_is_explicit_only() {
        let catalog = crate::catalog::targets();
        let choco: Vec<&dyn Target> =
            catalog.iter().map(|t| t.as_ref()).filter(|t| t.meta().id.starts_with("choco")).collect();
        let ids: Vec<&str> = choco.iter().map(|t| t.meta().id.as_str()).collect();
        assert_eq!(
            ids,
            ["choco", "choco-downloads", "choco-logs", "choco-leftovers", "choco-shims", "choco-installers"]
        );
        assert!(choco.iter().all(|t| t.meta().group == "Chocolatey"));
        let explicit: Vec<&str> =
            choco.iter().filter(|t| t.meta().explicit_only).map(|t| t.meta().id.as_str()).collect();
        assert_eq!(explicit, ["choco-installers"]);
    }

    // --- choco-downloads ---

    fn downloads_setup() -> Setup {
        let setup = Setup::new();
        setup.dir.file(r"t\Temp\chocolatey\foo\1.0\setup.exe", 4000);
        setup.dir.file(r"t\Temp\other\keep.txt", 100);
        setup.dir.file(r"w\Temp\chocolatey\bar\setup.exe", 500);
        setup
    }

    #[test]
    fn downloads_need_no_administrator_rights_and_leave_the_windows_temp_folder_alone_without_them() {
        let mut setup = downloads_setup();
        let target = ChocoFiles { administrator: Some(false), ..setup.target(choco_downloads) };
        assert!(target.can_clean());
        assert_eq!(analyze_target(&target).estimated_bytes, Some(4000));
        let result = clean(&target);
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(4000));
        assert!(!setup.temp.join(r"chocolatey\foo").exists());
        assert!(setup.temp.join(r"other\keep.txt").exists());
        assert!(setup.windows_temp.join(r"chocolatey\bar\setup.exe").exists());
    }

    #[test]
    fn downloads_include_the_windows_temp_folder_as_administrator() {
        let mut setup = downloads_setup();
        assert_eq!(clean(&setup.target(choco_downloads)).measured_bytes, Some(4500));
    }

    #[test]
    fn downloads_treat_an_empty_cache_location_as_the_default() {
        let mut setup = downloads_setup();
        setup.text(
            r"config\chocolatey.config",
            r#"<chocolatey><config><add key="cacheLocation" value="" /></config></chocolatey>"#,
        );
        assert!(setup.target(choco_downloads).can_clean());
    }

    #[test]
    fn downloads_only_report_a_folder_chosen_with_cache_location() {
        let mut setup = downloads_setup();
        let custom = setup.dir.path().join("mycache");
        setup.dir.file(r"mycache\a.bin", 77);
        let target = setup.target(choco_downloads);
        assert!(target.can_clean());
        setup.text(
            r"config\chocolatey.config",
            &format!(
                r#"<chocolatey><config><add key="cacheLocation" value="{}" /></config></chocolatey>"#,
                custom.display()
            ),
        );
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert_eq!(result.estimated_bytes, Some(77));
        assert!(result.message.contains("cacheLocation"), "{}", result.message);
        assert_eq!(target.clean(&CleanContext::default()).unwrap().status, Status::Skipped);
        assert!(custom.join("a.bin").exists());
        assert!(setup.temp.join(r"chocolatey\foo\1.0\setup.exe").exists());
    }

    #[test]
    fn downloads_report_an_unreadable_configuration_instead_of_guessing() {
        let mut setup = downloads_setup();
        setup.text(r"config\chocolatey.config", "<chocolatey><config>");
        let target = setup.target(choco_downloads);
        assert!(!target.can_clean());
        assert_eq!(analyze_target(&target).status, Status::Failed);
    }

    #[test]
    fn downloads_delete_nothing_while_chocolatey_runs() {
        let mut setup = downloads_setup();
        let target = ChocoFiles { running: Some(true), ..setup.target(choco_downloads) };
        assert_eq!(clean(&target).status, Status::Skipped);
        assert!(setup.temp.join(r"chocolatey\foo\1.0\setup.exe").exists());
    }

    #[test]
    fn downloads_ignore_a_download_folder_that_is_a_junction() {
        let mut setup = downloads_setup();
        let outside = TempDir::new();
        let keep = outside.file("keep.txt", 100);
        std::fs::remove_dir_all(setup.windows_temp.join("chocolatey")).unwrap();
        junction(&setup.windows_temp.join("chocolatey"), outside.path());
        assert_eq!(clean(&setup.target(choco_downloads)).status, Status::Success);
        assert!(keep.exists());
    }

    // --- choco-logs ---

    #[test]
    fn logs_deletes_rotated_logs_and_keeps_everything_else() {
        let mut setup = Setup::new();
        setup.file(r"logs\chocolatey.1.log", 300);
        setup.file(r"logs\choco.summary.12.log", 30);
        for kept in
            ["chocolatey.log", "choco.summary.log", "chocolatey-agent.log", "chocolatey.x.log", "chocolatey.1.log.txt"]
        {
            setup.file(&format!(r"logs\{kept}"), 100);
        }
        let target = setup.target(choco_logs);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(330));
        let result = clean(&target);
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(330));
        assert_eq!(std::fs::read_dir(setup.root.join("logs")).unwrap().count(), 5);
    }

    #[test]
    fn logs_reports_zero_and_says_rights_are_not_needed_when_there_is_nothing() {
        let mut setup = Setup::new();
        let target = ChocoFiles { administrator: Some(false), ..setup.target(choco_logs) };
        let result = analyze_target(&target);
        assert_eq!(result.estimated_bytes, Some(0));
        assert!(!result.message.contains("administrator"), "{}", result.message);
    }

    #[test]
    fn logs_reports_a_log_in_use_as_a_failure() {
        use std::os::windows::fs::OpenOptionsExt;
        let mut setup = Setup::new();
        let log = setup.file(r"logs\chocolatey.1.log", 100);
        let handle = std::fs::OpenOptions::new().read(true).share_mode(0).open(&log).unwrap();
        let result = clean(&setup.target(choco_logs));
        drop(handle);
        assert_eq!(result.status, Status::Failed, "{}", result.message);
    }

    // --- choco-leftovers ---

    fn leftovers_setup() -> Setup {
        let setup = Setup::new();
        for (relative, size) in [
            (r"lib-bad\gone\1.0\gone.nupkg", 1000),
            (r"lib-bkp\foo\1.1\foo.nupkg", 200),
            (r".chocolatey\foo.1.2.0\.files", 10),
            (r".chocolatey\foo.1.1.0\.files", 20),
            (r".chocolatey\gone.1.0.0\.registry", 30),
            (r".chocolatey\chocolatey.2.7.3\.files", 10),
            (r".chocolatey\notes\a.txt", 10),
            ("choco.exe.old", 5000),
            (r"bin\choco.exe.old", 40),
            (r"helpers\Chocolatey.PowerShell.dll.old", 50),
            (r"lib\foo\tools\data.old", 10),
            (r"config\chocolatey.config.backup", 10),
        ] {
            setup.file(relative, size);
        }
        setup
    }

    #[test]
    fn leftovers_deletes_leftovers_and_keeps_what_installed_packages_use() {
        let mut setup = leftovers_setup();
        let target = setup.target(choco_leftovers);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(6340));
        let result = clean(&target);
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(6340));
        for gone in [
            r"lib-bad\gone",
            r"lib-bkp\foo",
            r".chocolatey\foo.1.1.0",
            r".chocolatey\gone.1.0.0",
            "choco.exe.old",
            r"bin\choco.exe.old",
            r"helpers\Chocolatey.PowerShell.dll.old",
        ] {
            assert!(!setup.root.join(gone).exists(), "{gone}");
        }
        for kept in [
            "lib-bad",
            "lib-bkp",
            r".chocolatey\foo.1.2.0\.files",
            r".chocolatey\chocolatey.2.7.3\.files",
            r".chocolatey\notes\a.txt",
            "choco.exe",
            r"lib\foo\tools\data.old",
            r"config\chocolatey.config.backup",
        ] {
            assert!(setup.root.join(kept).exists(), "{kept}");
        }
        assert_eq!(calls_with(&setup.calls, "--limit-output").len(), 2);
    }

    #[test]
    fn leftovers_keeps_every_record_when_the_installed_packages_are_unknown() {
        for (case, status, output, major) in [
            ("choco list failed", RunStatus::NonZeroExit, "", 2),
            ("chocolatey is not listed", RunStatus::Success, "foo|1.2\r\n", 2),
            ("Chocolatey 1 would search online", RunStatus::Success, "chocolatey|1.4.0\r\n", 1),
        ] {
            let mut setup = leftovers_setup();
            *setup.list.lock().unwrap() = (status, output.to_string());
            let target = ChocoFiles { major_version: Some(major), ..setup.target(choco_leftovers) };
            assert!(analyze_target(&target).message.contains("records were not checked"), "{case}");
            assert_eq!(clean(&target).status, Status::Success, "{case}");
            assert!(setup.root.join(r".chocolatey\gone.1.0.0\.registry").exists(), "{case}");
            assert!(!setup.root.join(r"lib-bad\gone").exists(), "{case}");
        }
    }

    #[test]
    fn leftovers_does_not_follow_a_junction_in_place_of_lib_bad() {
        let mut setup = leftovers_setup();
        let outside = TempDir::new();
        let keep = outside.file("keep.txt", 100);
        std::fs::remove_dir_all(setup.root.join("lib-bad")).unwrap();
        junction(&setup.root.join("lib-bad"), outside.path());
        assert_eq!(clean(&setup.target(choco_leftovers)).status, Status::Success);
        assert!(keep.exists());
    }

    fn package(installed: &str) -> Package {
        let (id, version) = installed.split_once('|').unwrap();
        Package { id: id.to_string(), version: version.to_string() }
    }

    #[test]
    fn tells_orphaned_records_apart() {
        for (name, installed, expected) in [
            ("foo.1.2.0", "foo|1.2", false),
            ("foo.1.2", "foo|1.2.0.0", false),
            ("Foo.1.02.0", "foo|1.2.0", false),
            ("foo.1.2.0-beta1", "foo|1.2.0-Beta1", false),
            ("foo.1.2.0-beta1", "foo|1.2.0", true),
            ("foo.1.1.0", "foo|1.2.0", true),
            ("bar.1.1.0", "foo|1.2.0", true),
            ("foo.extension.1.0.0", "foo|1.2.0", true),
            ("dotnet4.5.2.4.5.2", "dotnet4.5.2|4.5.2", false),
            ("foo", "bar|1.0", false),
            ("foo.1.0.0", "foo|odd", false),
        ] {
            assert_eq!(is_record_orphaned(name, &[package(installed)], &[]), expected, "{name} with {installed}");
        }
    }

    #[test]
    fn keeps_the_record_of_a_package_folder_chocolatey_does_not_list() {
        assert!(!is_record_orphaned("broken.1.0.0", &[package("chocolatey|2.7.3")], &["broken".to_string()]));
    }

    #[test]
    fn normalizes_versions() {
        assert_eq!(normalize_version("1.2").as_deref(), Some("1.2.0.0"));
        assert_eq!(normalize_version("01.002.0.10-Beta.1+build.5").as_deref(), Some("1.2.0.10-beta.1"));
        for invalid in ["", "odd", "1.2.3.4.5", "1.", "1.2-", "1.2+", "1.2 ", "v1.2"] {
            assert_eq!(normalize_version(invalid), None, "{invalid}");
        }
    }

    // --- choco-shims ---

    fn shims_setup() -> Setup {
        let setup = Setup::new();
        for name in ["good", "broken", "offline", "program", "odd"] {
            setup.file(&format!(r"bin\{name}.exe"), 100);
        }
        setup.file(r"bin\broken.cmd", 100);
        setup.file(r"lib\good\good.exe", 100);
        setup
    }

    #[test]
    fn shims_deletes_only_shims_whose_program_is_gone_and_runs_nothing_else() {
        let mut setup = shims_setup();
        let target = setup.target(choco_shims);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(100));
        assert_eq!(clean(&target).status, Status::Success);
        let mut left: Vec<String> = std::fs::read_dir(setup.root.join("bin"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["broken.cmd", "good.exe", "odd.exe", "offline.exe", "program.exe"]);
        assert!(setup.offline.is_ascii_uppercase());
    }

    #[test]
    fn reads_the_shim_target_only_from_shimgen_output() {
        let output = "generated by Chocolatey's ShimGenerator\r\n Target: 'C:\\x\\y.exe'\r\n";
        assert_eq!(shim_target_from_help(output).as_deref(), Some(r"C:\x\y.exe"));
        assert_eq!(shim_target_from_help(" Target: 'C:\\x\\y.exe'"), None);
        assert_eq!(shim_target_from_help("generated by Chocolatey's ShimGenerator\r\n Target: '..\\y.exe'"), None);
    }

    #[test]
    fn accepts_the_exit_code_a_working_shim_returns() {
        let (tools, _calls) = fake_tools(&[], |file, arguments| {
            NativeRun::fake(file, arguments, RunStatus::NonZeroExit, "")
                .with_stdout("generated by Chocolatey's ShimGenerator\r\n Target: 'C:\\x\\y.exe'\r\n")
        });
        let target = ChocoFiles { tools, ..choco_shims() };
        assert_eq!(target.shim_target(Path::new(r"C:\fake\s.exe")).as_deref(), Some(r"C:\x\y.exe"));
    }

    #[test]
    fn does_not_take_an_ordinary_program_for_a_shim() {
        assert!(!is_chocolatey_shim(&Path::new(&win::system_folder()).join("whoami.exe")));
    }

    // --- choco-installers ---

    fn installers_setup() -> Setup {
        let setup = Setup::new();
        setup.file(r"lib\foo\tools\foo_x64.msi", 900);
        setup.text(
            r"lib\foo\tools\chocolateyInstall.ps1",
            "# old.zip\n$f = Join-Path $toolsDir 'foo_x64.msi'\nInstall-ChocolateyInstallPackage -File $f",
        );
        setup
    }

    #[test]
    fn installers_deletes_the_installer_the_install_script_used_and_nothing_else() {
        let mut setup = installers_setup();
        let kept = ["old.zip", "other.msi", "foo.exe", "foo.msi.txt", "LICENSE.txt", r"app\foo_x64.msi"];
        for name in kept {
            setup.file(&format!(r"lib\foo\tools\{name}"), 100);
        }
        let target = setup.target(choco_installers);
        assert_eq!(analyze_target(&target).estimated_bytes, Some(900));
        assert_eq!(clean(&target).status, Status::Success);
        let tools = setup.root.join(r"lib\foo\tools");
        assert!(!tools.join("foo_x64.msi").exists());
        for name in kept.iter().chain(&["chocolateyInstall.ps1"]) {
            assert!(tools.join(name).exists(), "{name}");
        }
    }

    #[test]
    fn installers_keeps_it_when_another_script_mentions_that_kind_of_file() {
        let mut setup = installers_setup();
        setup.text(r"lib\foo\tools\chocolateyUninstall.ps1", r#"msiexec /x (Get-Item "$toolsDir\*.msi")"#);
        assert_eq!(analyze_target(&setup.target(choco_installers)).estimated_bytes, Some(0));
    }

    #[test]
    fn installers_keeps_it_when_a_marker_exists() {
        for marker in [".SkipReducer", r"tools\.SkipReducer", ".chocolateyPending"] {
            let mut setup = installers_setup();
            setup.file(&format!(r"lib\foo\{marker}"), 1);
            assert_eq!(analyze_target(&setup.target(choco_installers)).estimated_bytes, Some(0), "{marker}");
        }
    }

    #[test]
    fn installers_keeps_files_of_a_package_that_does_not_use_an_install_helper() {
        let mut setup = installers_setup();
        setup.text(r"lib\foo\tools\chocolateyInstall.ps1", r"Copy-Item 'foo_x64.msi' C:\x");
        assert_eq!(analyze_target(&setup.target(choco_installers)).estimated_bytes, Some(0));
    }

    #[test]
    fn installers_never_looks_in_chocolatey_itself() {
        let mut setup = installers_setup();
        setup.file(r"lib\chocolatey\tools\a.zip", 100);
        setup.text(r"lib\chocolatey\tools\chocolateyInstall.ps1", "Get-ChocolateyUnzip a.zip");
        assert_eq!(analyze_target(&setup.target(choco_installers)).estimated_bytes, Some(900));
    }

    #[test]
    fn finds_install_helpers_only_as_whole_words() {
        assert!(uses_install_helper("install-chocolateyzippackage @args"));
        assert!(!uses_install_helper("Install-ChocolateyPackageX"));
        assert!(!uses_install_helper("MyInstall-ChocolateyPackage"));
    }

    #[test]
    fn refuses_a_file_set_outside_the_root() {
        let setup = Setup::new();
        let (root, temp) = (setup.root.to_string_lossy().into_owned(), setup.temp.to_string_lossy().into_owned());
        let set = FileSet { content: vec![temp.clone()], ..FileSet::default() };
        let error = ChocoFiles::file_deletion(&set, &root, "x").unwrap_err();
        assert!(error.contains("not a real folder in"), "{error}");
        let set = FileSet::files(vec![format!(r"{temp}\a.txt")]);
        let error = ChocoFiles::file_deletion(&set, &root, "x").unwrap_err();
        assert!(error.contains("not in a real folder in"), "{error}");
    }
}
