//! Small string and path helpers shared by the rest of Resik.

use std::io;
use std::path::Path;

/// Uppercases every character with its simple mapping, for case-insensitive
/// comparisons like .NET's OrdinalIgnoreCase.
fn fold(text: &str) -> String {
    text.chars().map(|c| c.to_uppercase().next().unwrap_or(c)).collect()
}

/// Case-insensitive equality (paths on Windows).
pub fn eq_ignore_case(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// Case-insensitive `starts_with`.
pub fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    fold(text).starts_with(&fold(prefix))
}

/// The number of characters, which is what column widths are counted in.
pub fn char_len(text: &str) -> usize {
    text.chars().count()
}

pub fn pad_right(text: &str, width: usize) -> String {
    let len = char_len(text);
    if len >= width { text.to_string() } else { format!("{text}{}", " ".repeat(width - len)) }
}

pub fn pad_left(text: &str, width: usize) -> String {
    let len = char_len(text);
    if len >= width { text.to_string() } else { format!("{}{text}", " ".repeat(width - len)) }
}

/// The first `count` characters of `text`.
pub fn take_chars(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

/// `text` without its first `count` characters.
pub fn skip_chars(text: &str, count: usize) -> String {
    text.chars().skip(count).collect()
}

/// Expands `%NAME%` references the way .NET's
/// `Environment.ExpandEnvironmentVariables` does: an unknown name is left as
/// it is, and its closing `%` may start the next reference.
pub fn expand_env_vars(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            result.push(chars[i]);
            i += 1;
            continue;
        }
        let Some(end) = chars[i + 1..].iter().position(|&c| c == '%').map(|p| p + i + 1) else {
            result.extend(&chars[i..]);
            break;
        };
        let name: String = chars[i + 1..end].iter().collect();
        match std::env::var(&name) {
            Ok(value) if !name.is_empty() => {
                result.push_str(&value);
                i = end + 1;
            }
            _ => {
                // Keep "%name" and continue at the second '%'.
                result.push('%');
                result.push_str(&name);
                i = end;
            }
        }
    }
    result
}

/// Matches a file name against a pattern with `*` and `?`, ignoring case,
/// like PowerShell's `-like` for the simple patterns Resik uses.
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = fold(pattern).chars().collect();
    let n: Vec<char> = fold(name).chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_n = 0usize;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            star_n = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            star_n += 1;
            ni = star_n;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// The full path of `path` (GetFullPathNameW: `..` and `.` resolved, links
/// not followed) without a trailing backslash, or `None` when it is invalid.
pub fn full_path(path: &str) -> Option<String> {
    let absolute = std::path::absolute(Path::new(path)).ok()?;
    Some(absolute.to_string_lossy().trim_end_matches('\\').to_string())
}

/// An I/O error's message without the " (os error N)" suffix.
pub fn io_reason(error: &io::Error) -> String {
    let text = error.to_string();
    match text.rfind(" (os error ") {
        Some(at) if text.ends_with(')') => text[..at].to_string(),
        _ => text,
    }
}

/// True for a fully qualified local path such as `C:\...`.
pub fn is_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_insensitive_comparisons() {
        assert!(eq_ignore_case(r"C:\Users\A", r"c:\users\a"));
        assert!(starts_with_ignore_case(r"C:\Users\A\x", r"c:\USERS\a\"));
        assert!(!starts_with_ignore_case(r"C:\Use", r"C:\Users"));
    }

    #[test]
    fn padding_counts_characters() {
        assert_eq!(pad_right("ab", 4), "ab  ");
        assert_eq!(pad_left("ab", 4), "  ab");
        assert_eq!(pad_left("abcde", 4), "abcde");
    }

    #[test]
    fn expands_known_variables_and_keeps_unknown_ones() {
        // SAFETY: tests that change the environment use names nothing else reads.
        unsafe { std::env::set_var("RESIK_TEST_EXPAND", "value") };
        assert_eq!(expand_env_vars("a%RESIK_TEST_EXPAND%b"), "avalueb");
        assert_eq!(expand_env_vars("%RESIK_NO_SUCH_VAR%"), "%RESIK_NO_SUCH_VAR%");
        assert_eq!(expand_env_vars("%RESIK_NO_SUCH_VAR%RESIK_TEST_EXPAND%"), "%RESIK_NO_SUCH_VARvalue");
        assert_eq!(expand_env_vars("100%"), "100%");
        assert_eq!(expand_env_vars("%%"), "%%");
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.log", "CBS.LOG"));
        assert!(wildcard_match("CbsPersist_*", "CbsPersist_2024.cab"));
        assert!(wildcard_match("thumbcache_*.db", "thumbcache_256.db"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("*.log", "cbs.log.old"));
        assert!(wildcard_match("*", ""));
        assert!(!wildcard_match("?", ""));
    }

    #[test]
    fn full_path_resolves_dots_and_trims() {
        assert_eq!(full_path(r"C:\a\..\b\").as_deref(), Some(r"C:\b"));
        assert_eq!(full_path(r"C:\").as_deref(), Some("C:"));
    }

    #[test]
    fn io_reason_drops_os_error_suffix() {
        let error = io::Error::from_raw_os_error(5);
        assert!(!io_reason(&error).contains("os error"));
    }
}
