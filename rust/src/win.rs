//! Thin wrappers around the few Windows API calls Resik needs. They are
//! declared here rather than taken from a crate, so Resik has no
//! dependencies and builds with both the MSVC and the GNU toolchain.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::null_mut;

pub type Handle = *mut c_void;
pub type Bool = i32;

#[repr(C)]
pub struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid { data1, data2, data3, data4 }
}

// Known folder IDs (KnownFolders.h).
pub const FOLDERID_DESKTOP: Guid = guid(0xB4BFCC3A, 0xDB2C, 0x424C, [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41]);
pub const FOLDERID_DOCUMENTS: Guid = guid(0xFDD39AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);
pub const FOLDERID_MUSIC: Guid = guid(0x4BD8D571, 0x6D19, 0x48D3, [0xBE, 0x97, 0x42, 0x22, 0x20, 0x08, 0x0E, 0x43]);
pub const FOLDERID_PICTURES: Guid = guid(0x33E28130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB]);
pub const FOLDERID_VIDEOS: Guid = guid(0x18989B1D, 0x99B5, 0x455B, [0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC]);
pub const FOLDERID_FAVORITES: Guid = guid(0x1777F761, 0x68AD, 0x4D8A, [0x87, 0xBD, 0x30, 0xB7, 0x59, 0xFA, 0x33, 0xDD]);
pub const FOLDERID_STARTUP: Guid = guid(0xB97D20BB, 0xF46A, 0x4C97, [0xBA, 0x10, 0x5E, 0x36, 0x08, 0x43, 0x08, 0x54]);
pub const FOLDERID_ROAMING_APP_DATA: Guid =
    guid(0x3EB685DB, 0x65F9, 0x4CF6, [0xA0, 0x3A, 0xE3, 0xEF, 0x65, 0x72, 0x9F, 0x3D]);
pub const FOLDERID_LOCAL_APP_DATA: Guid =
    guid(0xF1B32785, 0x6FBA, 0x4FCF, [0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91]);
pub const FOLDERID_PROGRAM_DATA: Guid =
    guid(0x62AB5D82, 0xFDC1, 0x4DC3, [0xA9, 0xDD, 0x07, 0x0D, 0x1D, 0x49, 0x5D, 0x97]);
pub const FOLDERID_PROFILE: Guid = guid(0x5E6C858F, 0x0E22, 0x4760, [0x9A, 0xFE, 0xEA, 0x33, 0x17, 0xB6, 0x71, 0x73]);
pub const FOLDERID_SYSTEM: Guid = guid(0x1AC14E77, 0x02E7, 0x4E5D, [0xB7, 0x44, 0x2E, 0xB1, 0xAE, 0x51, 0x98, 0xB7]);
pub const FOLDERID_WINDOWS: Guid = guid(0xF38BF404, 0x1D43, 0x42F2, [0x93, 0x05, 0x67, 0xDE, 0x0B, 0x28, 0xFC, 0x23]);
pub const FOLDERID_PROGRAM_FILES: Guid =
    guid(0x905E63B6, 0xC1BF, 0x494E, [0xB2, 0x9C, 0x65, 0xB7, 0x32, 0xD3, 0xD2, 0x1A]);
pub const FOLDERID_PROGRAM_FILES_X86: Guid =
    guid(0x7C5A40EF, 0xA0FB, 0x4BFC, [0x87, 0x4A, 0xC0, 0xF2, 0xE0, 0xB9, 0xFA, 0x8E]);
pub const FOLDERID_SCREENSHOTS: Guid =
    guid(0xB7BEDE81, 0xDF94, 0x4682, [0xA7, 0xD8, 0x57, 0xA5, 0x26, 0x20, 0xB8, 0x6F]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmallRect {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ConsoleScreenBufferInfo {
    size: Coord,
    cursor_position: Coord,
    attributes: u16,
    window: SmallRect,
    maximum_window_size: Coord,
}

const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: i32 = 1;
const TOKEN_ELEVATION_CLASS: i32 = 20;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
// SHEmptyRecycleBin flags (shellapi.h).
const SHERB_NOCONFIRMATION: u32 = 0x1;
const SHERB_NOPROGRESSUI: u32 = 0x2;
const SHERB_NOSOUND: u32 = 0x4;

pub type ControlHandler = unsafe extern "system" fn(u32) -> Bool;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDiskFreeSpaceExW(
        directory: *const u16,
        free_to_caller: *mut u64,
        total: *mut u64,
        total_free: *mut u64,
    ) -> Bool;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetStdHandle(which: u32) -> Handle;
    fn GetConsoleScreenBufferInfo(console: Handle, info: *mut ConsoleScreenBufferInfo) -> Bool;
    fn SetConsoleCtrlHandler(handler: Option<ControlHandler>, add: Bool) -> Bool;
    fn GetCurrentProcess() -> Handle;
    fn CloseHandle(handle: Handle) -> Bool;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> Bool;
    fn GetTokenInformation(token: Handle, class: i32, info: *mut c_void, length: u32, returned: *mut u32) -> Bool;
    fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> Bool;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, path: *mut *mut u16) -> i32;
    fn SHEmptyRecycleBinW(window: Handle, root: *const u16, flags: u32) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

/// A NUL-terminated UTF-16 copy of `text`.
pub fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

/// The path of a known folder, or `None` when Windows cannot provide it.
pub fn known_folder(id: &Guid) -> Option<String> {
    let mut path: *mut u16 = null_mut();
    // SAFETY: SHGetKnownFolderPath writes a CoTaskMemAlloc'd string to
    // `path`, which is freed below whether or not the call succeeded
    // (CoTaskMemFree accepts null).
    unsafe {
        let hr = SHGetKnownFolderPath(id, 0, null_mut(), &mut path);
        let result = if hr >= 0 && !path.is_null() {
            let len = (0..).take_while(|&i| *path.add(i) != 0).count();
            let slice = std::slice::from_raw_parts(path, len);
            Some(OsString::from_wide(slice).to_string_lossy().into_owned())
        } else {
            None
        };
        CoTaskMemFree(path.cast());
        result.filter(|p| !p.is_empty())
    }
}

/// A NUL-terminated UTF-16 string, as an owned String.
///
/// # Safety
/// `text` must point at a NUL-terminated UTF-16 string.
unsafe fn from_wide_ptr(text: *const u16) -> String {
    // SAFETY: the caller guarantees a NUL terminator.
    unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        OsString::from_wide(std::slice::from_raw_parts(text, len)).to_string_lossy().into_owned()
    }
}

/// The user profile folder, or `%USERPROFILE%`.
pub fn user_profile() -> String {
    known_folder(&FOLDERID_PROFILE).or_else(|| std::env::var("USERPROFILE").ok()).unwrap_or_default()
}

/// The root of the drive holding `path`, such as `C:\`.
pub fn path_root(path: &str) -> Option<String> {
    let mut root = std::path::PathBuf::new();
    for component in std::path::Path::new(path).components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => root.push(component),
            _ => break,
        }
    }
    let text = root.to_string_lossy().into_owned();
    if text.is_empty() { None } else { Some(text) }
}

/// Free bytes available to the current user and total bytes of the volume
/// holding `path`.
fn disk_space(path: &str) -> Option<(u64, u64)> {
    let root = wide(path);
    let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
    // SAFETY: `root` is NUL-terminated and the out pointers are valid.
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut total_free) };
    if ok != 0 { Some((free, total)) } else { None }
}

/// Free bytes available to the current user on the drive holding `path`.
pub fn free_space(path: &str) -> Option<u64> {
    disk_space(&path_root(path)?).map(|(free, _)| free)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveSpace {
    /// Such as "C:".
    pub name: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// Free and total bytes of each ready fixed drive. A drive that cannot be
/// read is left out.
pub fn drive_space() -> Vec<DriveSpace> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for bit in 0..26u8 {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + bit) as char);
        let root_wide = wide(&root);
        // SAFETY: `root_wide` is NUL-terminated.
        if unsafe { GetDriveTypeW(root_wide.as_ptr()) } != DRIVE_FIXED {
            continue;
        }
        if let Some((free, total)) = disk_space(&root) {
            drives.push(DriveSpace {
                name: root.trim_end_matches('\\').to_string(),
                free_bytes: free,
                total_bytes: total,
            });
        }
    }
    drives
}

/// The console window's width in columns, or `None` without a console.
pub fn console_width() -> Option<usize> {
    let mut info = ConsoleScreenBufferInfo::default();
    // SAFETY: GetStdHandle has no preconditions; `info` is plain data.
    let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) };
    if ok == 0 {
        return None;
    }
    let width = i32::from(info.window.right) - i32::from(info.window.left) + 1;
    usize::try_from(width).ok().filter(|&w| w > 0)
}

/// True when Resik runs elevated.
#[allow(dead_code)] // Used by the targets that need administrator rights.
pub fn is_administrator() -> bool {
    // SAFETY: the token handle is closed before returning; the elevation
    // value is a u32 of the size passed.
    unsafe {
        let mut token: Handle = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevated: u32 = 0;
        let mut length = 0u32;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elevated as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
            &mut length,
        );
        CloseHandle(token);
        ok != 0 && elevated != 0
    }
}

/// The current user's SID, such as `S-1-5-21-...`.
pub fn current_user_sid() -> Option<String> {
    // SAFETY: the token handle is closed before returning; the buffer is
    // large enough for a TOKEN_USER (its first field points at the SID inside
    // the same buffer); the string from ConvertSidToStringSidW is freed with
    // LocalFree.
    unsafe {
        let mut token: Handle = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buffer = [0u64; 64];
        let mut length = 0u32;
        let ok = GetTokenInformation(
            token,
            TOKEN_USER_CLASS,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut length,
        );
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        let sid = *buffer.as_ptr().cast::<*mut c_void>();
        let mut text: *mut u16 = null_mut();
        if ConvertSidToStringSidW(sid, &mut text) == 0 || text.is_null() {
            return None;
        }
        let result = from_wide_ptr(text);
        LocalFree(text.cast());
        Some(result)
    }
}

/// The roots (`C:\`) of the fixed and removable drives.
pub fn local_drive_roots() -> Vec<String> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| format!("{}:\\", (b'A' + bit) as char))
        .filter(|root| {
            let root_wide = wide(root);
            // SAFETY: `root_wide` is NUL-terminated.
            let kind = unsafe { GetDriveTypeW(root_wide.as_ptr()) };
            kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE
        })
        .collect()
}

/// Empties the Recycle Bin of every drive, the way PowerShell's
/// `Clear-RecycleBin -Force` does: no confirmation, progress window, or
/// sound. Returns the HRESULT, which is also a failure when the bin was
/// already empty.
pub fn empty_recycle_bin() -> i32 {
    // SAFETY: null window and root (all drives) are documented arguments.
    unsafe {
        SHEmptyRecycleBinW(null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND)
    }
}

/// Adds a console control (Ctrl+C) handler for the life of the program.
pub fn add_control_handler(handler: ControlHandler) {
    // SAFETY: `handler` is a plain function that lives for the program.
    unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
}

/// `%SystemRoot%\System32`.
pub fn system_folder() -> String {
    known_folder(&FOLDERID_SYSTEM).unwrap_or_else(|| {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        format!(r"{root}\System32")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::eq_ignore_case;
    use std::path::Path;

    fn env(name: &str) -> String {
        std::env::var(name).unwrap()
    }

    #[test]
    fn known_folders_match_their_environment_variables() {
        for (id, variable) in [
            (&FOLDERID_PROFILE, "USERPROFILE"),
            (&FOLDERID_LOCAL_APP_DATA, "LOCALAPPDATA"),
            (&FOLDERID_ROAMING_APP_DATA, "APPDATA"),
            (&FOLDERID_PROGRAM_DATA, "ProgramData"),
            (&FOLDERID_WINDOWS, "SystemRoot"),
            (&FOLDERID_PROGRAM_FILES, "ProgramFiles"),
            (&FOLDERID_PROGRAM_FILES_X86, "ProgramFiles(x86)"),
        ] {
            let folder = known_folder(id).unwrap_or_else(|| panic!("{variable}"));
            assert!(eq_ignore_case(&folder, &env(variable)), "{variable}: {folder}");
        }
        let system = known_folder(&FOLDERID_SYSTEM).unwrap();
        assert!(eq_ignore_case(&system, &format!(r"{}\System32", env("SystemRoot"))));
    }

    #[test]
    fn known_user_folders_resolve() {
        for (id, leaf) in [
            (&FOLDERID_DESKTOP, "Desktop"),
            (&FOLDERID_DOCUMENTS, "Documents"),
            (&FOLDERID_MUSIC, "Music"),
            (&FOLDERID_PICTURES, "Pictures"),
            (&FOLDERID_VIDEOS, "Videos"),
            (&FOLDERID_FAVORITES, "Favorites"),
            (&FOLDERID_STARTUP, "Startup"),
        ] {
            let folder = known_folder(id).unwrap_or_else(|| panic!("{leaf}"));
            let name = Path::new(&folder).file_name().unwrap().to_string_lossy().into_owned();
            assert!(eq_ignore_case(&name, leaf), "{leaf}: {folder}");
        }
    }

    #[test]
    fn path_roots() {
        assert_eq!(path_root(r"C:\Users\x").as_deref(), Some(r"C:\"));
        assert_eq!(path_root("relative"), None);
    }

    #[test]
    fn system_drive_has_space() {
        let system = env("SystemDrive");
        assert!(free_space(&format!(r"{system}\Windows")).is_some());
        assert!(drive_space().iter().any(|d| eq_ignore_case(&d.name, &system)));
    }

    #[test]
    fn current_user_has_a_sid() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
    }

    #[test]
    fn local_drives_include_the_system_drive() {
        let system = format!(r"{}\", env("SystemDrive"));
        assert!(local_drive_roots().iter().any(|root| eq_ignore_case(root, &system)));
    }

    #[test]
    fn administrator_check_runs() {
        // Whether elevated or not, the call must not fail or panic.
        let _ = is_administrator();
    }
}
