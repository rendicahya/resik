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

// Processes (tlhelp32.h, winnt.h).
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
#[cfg(not(test))]
const PROCESS_TERMINATE: u32 = 0x0001;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const MAX_PATH: usize = 260;

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    priority_class_base: i32,
    flags: u32,
    exe_file: [u16; MAX_PATH],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> Bool;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> Bool;
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> Bool;
    fn OpenProcess(access: u32, inherit: Bool, process_id: u32) -> Handle;
    fn QueryFullProcessImageNameW(process: Handle, flags: u32, name: *mut u16, size: *mut u32) -> Bool;
    #[cfg(not(test))]
    fn TerminateProcess(process: Handle, exit_code: u32) -> Bool;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> Bool;
    fn GetTokenInformation(token: Handle, class: i32, info: *mut c_void, length: u32, returned: *mut u32) -> Bool;
    fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> Bool;
}

// Registry (winreg.h, winnt.h). Predefined keys are sign-extended LONGs.
const HKEY_LOCAL_MACHINE: Handle = 0x8000_0002u32 as i32 as isize as Handle;
const KEY_READ: u32 = 0x0002_0019;
const KEY_SET_VALUE: u32 = 0x0002;
const KEY_WOW64_64KEY: u32 = 0x0100;
#[cfg(not(test))]
const REG_DWORD: u32 = 4;
const RRF_RT_REG_SZ: u32 = 0x0000_0002;
const ERROR_SUCCESS: i32 = 0;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_NO_MORE_ITEMS: i32 = 259;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(key: Handle, subkey: *const u16, options: u32, access: u32, result: *mut Handle) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
    fn RegEnumKeyExW(
        key: Handle,
        index: u32,
        name: *mut u16,
        name_length: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_length: *mut u32,
        last_write: *mut c_void,
    ) -> i32;
    fn RegEnumValueW(
        key: Handle,
        index: u32,
        name: *mut u16,
        name_length: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_length: *mut u32,
    ) -> i32;
    fn RegGetValueW(
        key: Handle,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        data_length: *mut u32,
    ) -> i32;
    #[cfg(not(test))]
    fn RegSetValueExW(key: Handle, name: *const u16, reserved: u32, kind: u32, data: *const u8, length: u32) -> i32;
    #[cfg(not(test))]
    fn RegDeleteValueW(key: Handle, name: *const u16) -> i32;
}

fn registry_error(code: i32) -> String {
    crate::util::io_reason(&std::io::Error::from_raw_os_error(code))
}

/// An open key under HKEY_LOCAL_MACHINE, in the 64-bit registry view;
/// closed on drop.
pub struct RegistryKey(Handle);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        // SAFETY: the handle came from RegOpenKeyExW and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

impl RegistryKey {
    /// Opens `HKLM\<subkey>` to read, or also to set values with `write`.
    pub fn open_local_machine(subkey: &str, write: bool) -> Result<RegistryKey, String> {
        let name = wide(subkey);
        let access = KEY_READ | KEY_WOW64_64KEY | if write { KEY_SET_VALUE } else { 0 };
        let mut key: Handle = null_mut();
        // SAFETY: `name` is NUL-terminated and `key` is a valid out pointer.
        let code = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, name.as_ptr(), 0, access, &mut key) };
        if code != ERROR_SUCCESS {
            return Err(format!(r"Could not open HKLM\{subkey}: {}", registry_error(code)));
        }
        Ok(RegistryKey(key))
    }

    /// The names of the subkeys.
    pub fn subkey_names(&self) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        for index in 0.. {
            // Key names are at most 255 characters.
            let mut buffer = [0u16; 256];
            let mut length = buffer.len() as u32;
            // SAFETY: `buffer` holds `length` characters; the optional
            // arguments are null.
            let code = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    buffer.as_mut_ptr(),
                    &mut length,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            match code {
                ERROR_SUCCESS => names.push(String::from_utf16_lossy(&buffer[..length as usize])),
                ERROR_NO_MORE_ITEMS => break,
                _ => return Err(registry_error(code)),
            }
        }
        Ok(names)
    }

    /// The names of this key's values.
    pub fn value_names(&self) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        for index in 0.. {
            // Value names are at most 16383 characters.
            let mut buffer = vec![0u16; 16384];
            let mut length = buffer.len() as u32;
            // SAFETY: `buffer` holds `length` characters; type and data are
            // not requested.
            let code = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    buffer.as_mut_ptr(),
                    &mut length,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            match code {
                ERROR_SUCCESS => names.push(String::from_utf16_lossy(&buffer[..length as usize])),
                ERROR_NO_MORE_ITEMS => break,
                _ => return Err(registry_error(code)),
            }
        }
        Ok(names)
    }

    /// A REG_SZ or REG_EXPAND_SZ value (expanded), or `None` when it is
    /// missing or of another type.
    pub fn string_value(&self, name: &str) -> Option<String> {
        let value = wide(name);
        let mut buffer = vec![0u16; 512];
        loop {
            let mut bytes = (buffer.len() * 2) as u32;
            // SAFETY: `buffer` holds `bytes` bytes; RegGetValueW
            // NUL-terminates the string it writes.
            let code = unsafe {
                RegGetValueW(
                    self.0,
                    std::ptr::null(),
                    value.as_ptr(),
                    RRF_RT_REG_SZ,
                    null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            match code {
                ERROR_SUCCESS => {
                    let length = (bytes as usize / 2).min(buffer.len());
                    let text = &buffer[..length];
                    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                    return Some(String::from_utf16_lossy(&text[..end]));
                }
                ERROR_MORE_DATA => buffer.resize((bytes as usize / 2).max(buffer.len() * 2) + 1, 0),
                _ => return None,
            }
        }
    }

    /// Sets a REG_DWORD value. Tests can never write the registry.
    pub fn set_dword(&self, name: &str, data: u32) -> Result<(), String> {
        #[cfg(test)]
        {
            let _ = (name, data);
            Err("Tests must not write the registry.".to_string())
        }
        #[cfg(not(test))]
        {
            let value = wide(name);
            let bytes = data.to_le_bytes();
            // SAFETY: `value` is NUL-terminated and `bytes` holds 4 bytes.
            let code = unsafe { RegSetValueExW(self.0, value.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4) };
            if code == ERROR_SUCCESS { Ok(()) } else { Err(registry_error(code)) }
        }
    }

    /// Deletes a value. Tests can never write the registry.
    pub fn delete_value(&self, name: &str) -> Result<(), String> {
        #[cfg(test)]
        {
            let _ = name;
            Err("Tests must not write the registry.".to_string())
        }
        #[cfg(not(test))]
        {
            let value = wide(name);
            // SAFETY: `value` is NUL-terminated.
            let code = unsafe { RegDeleteValueW(self.0, value.as_ptr()) };
            if code == ERROR_SUCCESS { Ok(()) } else { Err(registry_error(code)) }
        }
    }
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
    let info = screen_buffer_info()?;
    let width = i32::from(info.window.right) - i32::from(info.window.left) + 1;
    usize::try_from(width).ok().filter(|&w| w > 0)
}

fn screen_buffer_info() -> Option<ConsoleScreenBufferInfo> {
    let mut info = ConsoleScreenBufferInfo::default();
    // SAFETY: GetStdHandle has no preconditions; `info` is plain data.
    let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) };
    (ok != 0).then_some(info)
}

// The interactive picker's console calls (wincon.h, consoleapi.h).
const STD_INPUT_HANDLE: u32 = -10i32 as u32;
const KEY_EVENT: u16 = 0x0001;
const MOUSE_EVENT: u16 = 0x0002;
const FROM_LEFT_1ST_BUTTON_PRESSED: u32 = 0x0001;
const DOUBLE_CLICK: u32 = 0x0002;
const MOUSE_WHEELED: u32 = 0x0004;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 0x102;
pub const ENABLE_MOUSE_INPUT: u32 = 0x0010;
pub const ENABLE_QUICK_EDIT_MODE: u32 = 0x0040;
pub const ENABLE_EXTENDED_FLAGS: u32 = 0x0080;

/// INPUT_RECORD: the event type, then a 16-byte union of KEY_EVENT_RECORD
/// and MOUSE_EVENT_RECORD, read here as four little-endian u32 values.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputRecord {
    event_type: u16,
    _padding: u16,
    event: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ConsoleCursorInfo {
    size: u32,
    visible: Bool,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleMode(console: Handle, mode: *mut u32) -> Bool;
    fn SetConsoleMode(console: Handle, mode: u32) -> Bool;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn ReadConsoleInputW(console: Handle, buffer: *mut InputRecord, length: u32, read: *mut u32) -> Bool;
    fn SetConsoleCursorPosition(console: Handle, position: Coord) -> Bool;
    fn GetConsoleCursorInfo(console: Handle, info: *mut ConsoleCursorInfo) -> Bool;
    fn SetConsoleCursorInfo(console: Handle, info: *const ConsoleCursorInfo) -> Bool;
    fn SetConsoleTextAttribute(console: Handle, attributes: u16) -> Bool;
}

fn input_handle() -> Handle {
    // SAFETY: GetStdHandle has no preconditions.
    unsafe { GetStdHandle(STD_INPUT_HANDLE) }
}

fn output_handle() -> Handle {
    // SAFETY: GetStdHandle has no preconditions.
    unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
}

/// The console input mode, or `None` when standard input is not a console.
pub fn console_input_mode() -> Option<u32> {
    let mut mode = 0u32;
    // SAFETY: `mode` is a valid u32 to write to.
    let ok = unsafe { GetConsoleMode(input_handle(), &mut mode) };
    (ok != 0).then_some(mode)
}

pub fn set_console_input_mode(mode: u32) -> bool {
    // SAFETY: plain values only.
    unsafe { SetConsoleMode(input_handle(), mode) != 0 }
}

/// A key press, a left click, or a wheel turn read from the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleInput {
    Key {
        virtual_key: u16,
        character: u16,
    },
    /// The clicked console buffer row.
    Click {
        y: i64,
    },
    /// Positive away from the user.
    Wheel {
        delta: i16,
    },
}

/// Waits up to `timeout_ms` for a key press, a left click, or a wheel turn.
/// `Ok(None)` when none arrived, so the caller can notice Ctrl+C between
/// calls; `Err` when the console cannot be read.
pub fn read_console_input(timeout_ms: u32) -> Result<Option<ConsoleInput>, ()> {
    let handle = input_handle();
    let end = std::time::Instant::now() + std::time::Duration::from_millis(u64::from(timeout_ms));
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now()).as_millis();
        if left == 0 {
            return Ok(None);
        }
        // SAFETY: plain values only.
        match unsafe { WaitForSingleObject(handle, left as u32) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(None),
            _ => return Err(()),
        }
        let mut record = InputRecord::default();
        let mut read = 0u32;
        // SAFETY: the buffer holds one record, the length passed.
        if unsafe { ReadConsoleInputW(handle, &mut record, 1, &mut read) } == 0 {
            return Err(());
        }
        if read == 0 {
            continue;
        }
        let [first, second, third, fourth] = record.event;
        if record.event_type == KEY_EVENT && first != 0 {
            return Ok(Some(ConsoleInput::Key { virtual_key: (second >> 16) as u16, character: (third >> 16) as u16 }));
        }
        if record.event_type == MOUSE_EVENT {
            let (buttons, flags) = (second, fourth);
            let press = (flags == 0 || flags == DOUBLE_CLICK) && buttons & FROM_LEFT_1ST_BUTTON_PRESSED != 0;
            if press {
                return Ok(Some(ConsoleInput::Click { y: i64::from((first >> 16) as u16 as i16) }));
            }
            if flags == MOUSE_WHEELED {
                return Ok(Some(ConsoleInput::Wheel { delta: (buttons >> 16) as u16 as i16 }));
            }
        }
    }
}

/// The console window's height in lines, or `None` without a console.
pub fn console_height() -> Option<usize> {
    let info = screen_buffer_info()?;
    let height = i32::from(info.window.bottom) - i32::from(info.window.top) + 1;
    usize::try_from(height).ok()
}

/// The cursor's row in the console buffer.
pub fn console_cursor_row() -> Option<i64> {
    screen_buffer_info().map(|info| i64::from(info.cursor_position.y))
}

/// Moves the cursor to the start of a console buffer row.
pub fn set_console_cursor_row(row: i64) {
    let y = row.clamp(0, i64::from(i16::MAX)) as i16;
    // SAFETY: plain values only.
    unsafe { SetConsoleCursorPosition(output_handle(), Coord { x: 0, y }) };
}

pub fn console_cursor_visible() -> Option<bool> {
    let mut info = ConsoleCursorInfo::default();
    // SAFETY: `info` is plain data.
    let ok = unsafe { GetConsoleCursorInfo(output_handle(), &mut info) };
    (ok != 0).then_some(info.visible != 0)
}

pub fn set_console_cursor_visible(visible: bool) {
    let mut info = ConsoleCursorInfo::default();
    // SAFETY: `info` is plain data.
    unsafe {
        if GetConsoleCursorInfo(output_handle(), &mut info) != 0 {
            info.visible = Bool::from(visible);
            SetConsoleCursorInfo(output_handle(), &info);
        }
    }
}

/// The console's text attributes (colors), or `None` without a console.
pub fn console_text_attribute() -> Option<u16> {
    screen_buffer_info().map(|info| info.attributes)
}

pub fn set_console_text_attribute(attributes: u16) {
    // SAFETY: plain values only.
    unsafe { SetConsoleTextAttribute(output_handle(), attributes) };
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

/// A running process, from a process snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub id: u32,
    pub parent_id: u32,
    /// The executable's file name, such as `chrome.exe`.
    pub exe_name: String,
}

/// Every running process (CreateToolhelp32Snapshot).
pub fn processes() -> Vec<ProcessInfo> {
    let mut found = Vec::new();
    // SAFETY: the snapshot handle is closed before returning; `entry.size` is
    // set to the structure's size as Process32FirstW requires, and
    // `exe_file` is NUL-terminated by the API.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return found;
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry.exe_file.iter().position(|&c| c == 0).unwrap_or(MAX_PATH);
            found.push(ProcessInfo {
                id: entry.process_id,
                parent_id: entry.parent_process_id,
                exe_name: OsString::from_wide(&entry.exe_file[..length]).to_string_lossy().into_owned(),
            });
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// The Windows session (signed-in user session) a process runs in.
pub fn process_session(process_id: u32) -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: `session` is a valid u32 to write to.
    (unsafe { ProcessIdToSessionId(process_id, &mut session) } != 0).then_some(session)
}

/// The full path of a process's executable, when it can be read.
pub fn process_path(process_id: u32) -> Option<String> {
    // SAFETY: the process handle is closed before returning; `size` holds
    // the buffer's length in characters and receives the path's length.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if process.is_null() {
            return None;
        }
        let mut buffer = vec![0u16; 32768];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut size);
        CloseHandle(process);
        (ok != 0).then(|| OsString::from_wide(&buffer[..size as usize]).to_string_lossy().into_owned())
    }
}

/// Stops a process at once, like `Stop-Process -Force`; false when it could
/// not be opened or stopped.
#[cfg(not(test))]
pub fn terminate_process(process_id: u32) -> bool {
    // SAFETY: the process handle is closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, process_id);
        if process.is_null() {
            return false;
        }
        let ok = TerminateProcess(process, 1);
        CloseHandle(process);
        ok != 0
    }
}

/// Tests never stop a real process.
#[cfg(test)]
pub fn terminate_process(_process_id: u32) -> bool {
    false
}

// version.dll is loaded from System32 at run time: the GNU toolchain ships no
// import library for it.
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
}

type GetFileVersionInfoSizeFn = unsafe extern "system" fn(*const u16, *mut u32) -> u32;
type GetFileVersionInfoFn = unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> Bool;
type VerQueryValueFn = unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> Bool;

struct VersionApi {
    size: GetFileVersionInfoSizeFn,
    info: GetFileVersionInfoFn,
    query: VerQueryValueFn,
}

/// The three version.dll functions; the library stays loaded.
fn version_api() -> Option<VersionApi> {
    let name = wide("version.dll");
    // SAFETY: `name` is NUL-terminated; each address comes from the named
    // export of version.dll, whose signature matches the type it becomes.
    unsafe {
        let module = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return None;
        }
        let find = |export: &[u8]| Some(GetProcAddress(module, export.as_ptr())).filter(|a| !a.is_null());
        Some(VersionApi {
            size: std::mem::transmute::<*mut c_void, GetFileVersionInfoSizeFn>(find(b"GetFileVersionInfoSizeW\0")?),
            info: std::mem::transmute::<*mut c_void, GetFileVersionInfoFn>(find(b"GetFileVersionInfoW\0")?),
            query: std::mem::transmute::<*mut c_void, VerQueryValueFn>(find(b"VerQueryValueW\0")?),
        })
    }
}

/// The parts of a file's version resource Resik reads, like .NET's
/// FileVersionInfo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileVersion {
    pub product_major: u32,
    pub file_description: String,
    pub product_name: String,
}

/// The version resource of a file; all fields empty or zero when it has
/// none, `None` when the file cannot be read.
pub fn file_version(path: &str) -> Option<FileVersion> {
    let api = version_api()?;
    let file = wide(path);
    let mut handle = 0u32;
    // SAFETY: `file` is NUL-terminated; the buffer has the size Windows asked
    // for, and every pointer VerQueryValueW returns points into it and is
    // read only while it lives, within the length it reports.
    unsafe {
        let size = (api.size)(file.as_ptr(), &mut handle);
        if size == 0 {
            return std::path::Path::new(path).is_file().then(FileVersion::default);
        }
        let mut data = vec![0u8; size as usize];
        if (api.info)(file.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let block: *const c_void = data.as_ptr().cast();
        let query = |sub_block: &str| -> Option<(*const u8, u32)> {
            let name = wide(sub_block);
            let mut buffer: *mut c_void = null_mut();
            let mut length = 0u32;
            ((api.query)(block, name.as_ptr(), &mut buffer, &mut length) != 0 && !buffer.is_null())
                .then_some((buffer as *const u8, length))
        };
        let mut version = FileVersion::default();
        if let Some((fixed, length)) = query("\\")
            && length >= 20
        {
            // VS_FIXEDFILEINFO: dwProductVersionMS is the fifth DWORD.
            let product_ms = std::ptr::read_unaligned(fixed.add(16).cast::<u32>());
            version.product_major = product_ms >> 16;
        }
        let text = |code_page: &str, key: &str| -> Option<String> {
            let (pointer, length) = query(&format!("\\StringFileInfo\\{code_page}\\{key}"))?;
            let characters = std::slice::from_raw_parts(pointer.cast::<u16>(), length as usize);
            let end = characters.iter().position(|&c| c == 0).unwrap_or(characters.len());
            Some(OsString::from_wide(&characters[..end]).to_string_lossy().into_owned())
        };
        // The file's own language first, then the code pages .NET also tries.
        let mut code_pages = Vec::new();
        if let Some((translation, length)) = query("\\VarFileInfo\\Translation")
            && length >= 4
        {
            let language = std::ptr::read_unaligned(translation.cast::<u16>());
            let code_page = std::ptr::read_unaligned(translation.add(2).cast::<u16>());
            code_pages.push(format!("{language:04x}{code_page:04x}"));
        }
        code_pages.extend(["040904b0", "040904e4", "04090000"].map(String::from));
        for code_page in &code_pages {
            let description = text(code_page, "FileDescription");
            let product = text(code_page, "ProductName");
            if description.is_some() || product.is_some() {
                version.file_description = description.unwrap_or_default();
                version.product_name = product.unwrap_or_default();
                break;
            }
        }
        Some(version)
    }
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
    fn reads_the_registry_but_never_writes_it_in_tests() {
        let key = RegistryKey::open_local_machine(r"SOFTWARE\Microsoft\Windows\CurrentVersion", false).unwrap();
        let names = key.subkey_names().unwrap();
        assert!(names.iter().any(|n| eq_ignore_case(n, "Explorer")));
        assert!(key.value_names().unwrap().iter().any(|n| eq_ignore_case(n, "ProgramFilesDir")));
        let program_files = key.string_value("ProgramFilesDir").unwrap();
        assert!(eq_ignore_case(&program_files, &env("ProgramFiles")), "{program_files}");
        assert_eq!(key.string_value("NoSuchValueResik"), None);
        assert!(RegistryKey::open_local_machine(r"SOFTWARE\NoSuchKeyResik", false).is_err());
        assert_eq!(key.set_dword("ResikTest", 0).unwrap_err(), "Tests must not write the registry.");
        assert_eq!(key.delete_value("ResikTest").unwrap_err(), "Tests must not write the registry.");
    }

    #[test]
    fn reads_file_version_resources() {
        let whoami = file_version(&format!(r"{}\whoami.exe", system_folder())).unwrap();
        assert!(whoami.product_major >= 10, "{whoami:?}");
        assert!(!whoami.file_description.is_empty(), "{whoami:?}");
        let temp = crate::test_support::TempDir::new();
        let plain = temp.file("plain.txt", 10);
        assert_eq!(file_version(&plain.to_string_lossy()), Some(FileVersion::default()));
        assert_eq!(file_version(&temp.path().join("missing.exe").to_string_lossy()), None);
    }

    #[test]
    fn administrator_check_runs() {
        // Whether elevated or not, the call must not fail or panic.
        let _ = is_administrator();
    }
}
