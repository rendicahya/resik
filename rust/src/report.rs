//! Console summaries. These functions return lines so they can be tested
//! without capturing output. A width of 0 means no limit (output redirected).

use crate::model::{Operation, Status, Target, TargetResult};
use crate::util::{char_len, pad_left, pad_right, skip_chars, take_chars};
use crate::win::DriveSpace;

/// A size such as "1.5 GB"; `None` ("not measured") is never shown as zero.
pub fn format_size(bytes: Option<i64>) -> String {
    let Some(bytes) = bytes else { return "n/a".to_string() };
    // Measured changes can be negative, for example when free space shrinks.
    let sign = if bytes < 0 { "-" } else { "" };
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = (bytes as f64).abs();
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        return format!("{sign}{value} B");
    }
    // Rounds half away from zero, like .NET's "0.0" format.
    let rounded = (value * 10.0).round() / 10.0;
    format!("{sign}{rounded:.1} {}", UNITS[unit])
}

pub fn format_size_u64(bytes: Option<u64>) -> String {
    format_size(bytes.map(|b| i64::try_from(b).unwrap_or(i64::MAX)))
}

/// "1 target", "3 targets".
pub fn format_count(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

/// The free space lines: the title, then one line per drive; nothing without
/// drives.
pub fn format_drive_space(drives: &[DriveSpace], title: &str) -> Vec<String> {
    if drives.is_empty() {
        return Vec::new();
    }
    let rows: Vec<(String, String, String, i64)> = drives
        .iter()
        .map(|d| {
            let percent = if d.total_bytes > 0 {
                (100.0 * d.free_bytes as f64 / d.total_bytes as f64).round_ties_even() as i64
            } else {
                0
            };
            (d.name.clone(), format_size_u64(Some(d.free_bytes)), format_size_u64(Some(d.total_bytes)), percent)
        })
        .collect();
    let name_width = rows.iter().map(|r| char_len(&r.0)).max().unwrap_or(0);
    let free_width = rows.iter().map(|r| char_len(&r.1)).max().unwrap_or(0);
    let total_width = rows.iter().map(|r| char_len(&r.2)).max().unwrap_or(0);

    let mut lines = vec![title.to_string()];
    for (name, free, total, percent) in rows {
        lines.push(format!(
            "  {}  {} free of {} ({percent}%)",
            pad_right(&name, name_width),
            pad_left(&free, free_width),
            pad_left(&total, total_width)
        ));
    }
    lines
}

/// Shortens the user profile folder in `text` to "~" where it starts a path.
pub fn display_text(text: &str, user_profile: &str) -> String {
    let profile: Vec<char> = user_profile.trim_end_matches('\\').chars().collect();
    if text.is_empty() || profile.is_empty() {
        return text.to_string();
    }
    let fold = |c: char| c.to_uppercase().next().unwrap_or(c);
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::new();
    let mut i = 0;
    while i < chars.len() {
        let preceded_ok = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '\\');
        let matches = i + profile.len() <= chars.len()
            && chars[i..i + profile.len()].iter().zip(&profile).all(|(a, b)| fold(*a) == fold(*b));
        if preceded_ok && matches {
            let next = chars.get(i + profile.len());
            if next.is_none_or(|&c| c == '\\' || c.is_whitespace() || matches!(c, ')' | ',' | ';')) {
                result.push('~');
                i += profile.len();
                continue;
            }
        }
        result.push(chars[i]);
        i += 1;
    }
    result
}

pub fn display(text: &str) -> String {
    display_text(text, &crate::win::user_profile())
}

/// Cuts text to `width` characters, ending with "..." when cut. 0 means no
/// limit.
pub fn limit_text(text: &str, width: usize) -> String {
    if width == 0 || char_len(text) <= width {
        return text.to_string();
    }
    if width <= 3 {
        return take_chars(text, width);
    }
    format!("{}...", take_chars(text, width - 3))
}

/// Wraps text at spaces into lines of at most `width` characters, each
/// starting with `indent`. A width of 0 or less means no wrapping.
pub fn split_text(text: &str, width: i64, indent: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let room = width - char_len(indent) as i64;
    if width <= 0 || room < 10 {
        return vec![format!("{indent}{text}")];
    }
    let room = room as usize;
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let mut word = word.to_string();
        while char_len(&word) > room {
            if !line.is_empty() {
                lines.push(format!("{indent}{line}"));
                line.clear();
            }
            lines.push(format!("{indent}{}", take_chars(&word, room)));
            word = skip_chars(&word, room);
        }
        if line.is_empty() {
            line = word;
        } else if char_len(&line) + 1 + char_len(&word) <= room {
            line.push(' ');
            line.push_str(&word);
        } else {
            lines.push(format!("{indent}{line}"));
            line = word;
        }
    }
    if !line.is_empty() {
        lines.push(format!("{indent}{line}"));
    }
    lines
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisGroup {
    /// Can be cleaned.
    Ready,
    /// Resik only reports its size.
    ReportOnly,
    /// The tool is not installed (a Skipped result starting "Not detected:").
    NotFound,
    Skipped,
    Problem,
}

/// The section an analysis result is shown in. `target` is `None` when the
/// target is unknown.
pub fn analysis_group(result: &TargetResult, target: Option<&dyn Target>) -> AnalysisGroup {
    match result.status {
        Status::AnalysisOnly => match target {
            Some(t) if !t.can_clean() => AnalysisGroup::ReportOnly,
            _ => AnalysisGroup::Ready,
        },
        Status::Skipped if result.message.starts_with("Not detected:") => AnalysisGroup::NotFound,
        Status::Skipped => AnalysisGroup::Skipped,
        _ => AnalysisGroup::Problem,
    }
}

pub fn find_target<'a>(targets: &[&'a dyn Target], id: &str) -> Option<&'a dyn Target> {
    targets.iter().copied().find(|t| t.meta().id == id)
}

struct SummaryEntry {
    index: usize,
    id: String,
    bytes: Option<u64>,
    size: String,
    status: Status,
    message: String,
    group: AnalysisGroup,
    first: bool,
}

/// The analysis report: cleanable targets sorted by size, then targets Resik
/// only reports (with the reason), skipped targets, and problems. Tools that
/// are not installed are left out unless `show_not_found` (the user named
/// them with `--only`), which adds one line naming them.
pub fn format_summary(
    results: &[TargetResult],
    targets: &[&dyn Target],
    width: usize,
    show_not_found: bool,
) -> Vec<String> {
    if results.is_empty() {
        return vec!["No results.".to_string()];
    }
    let entries: Vec<SummaryEntry> = results
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let target = find_target(targets, &r.target_id);
            SummaryEntry {
                index: i + 1,
                id: r.target_id.clone(),
                bytes: r.estimated_bytes,
                size: if r.estimated_bytes.is_none() { "?".to_string() } else { format_size_u64(r.estimated_bytes) },
                status: r.status,
                message: display(&r.message),
                group: analysis_group(r, target),
                first: target.is_some_and(|t| t.meta().list_first),
            }
        })
        .collect();

    let of = |group: AnalysisGroup| entries.iter().filter(move |e| e.group == group).collect::<Vec<_>>();
    // List-first targets first; then known sizes, largest first; unknown last.
    let mut ready = of(AnalysisGroup::Ready);
    ready.sort_by(|a, b| {
        b.first
            .cmp(&a.first)
            .then(a.bytes.is_none().cmp(&b.bytes.is_none()))
            .then(b.bytes.cmp(&a.bytes))
            .then(a.index.cmp(&b.index))
    });
    let mut report_only = of(AnalysisGroup::ReportOnly);
    report_only.sort_by(|a, b| b.first.cmp(&a.first).then(a.index.cmp(&b.index)));
    let skipped = of(AnalysisGroup::Skipped);
    let problems = of(AnalysisGroup::Problem);
    let not_found = of(AnalysisGroup::NotFound);

    let sized: Vec<&SummaryEntry> = ready.iter().chain(report_only.iter()).copied().collect();
    // The ID column is at least as wide as the section headings above it.
    let id_width = sized
        .iter()
        .chain(skipped.iter())
        .chain(problems.iter())
        .map(|e| char_len(&e.id))
        .max()
        .unwrap_or(0)
        .max("Ready to clean".len() - 2);
    let size_width = sized.iter().map(|e| char_len(&e.size)).max().unwrap_or(0).max(4);
    let details_at = 2 + id_width + 2 + size_width + 2;
    let details_width = if width > 0 { width.saturating_sub(1 + details_at) } else { 0 };
    let wrap = width as i64 - 1;

    let mut lines: Vec<String> = Vec::new();
    let heading = |lines: &mut Vec<String>, title: &str| {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("{}  {}", pad_right(title, 2 + id_width), pad_left("Size", size_width)));
    };
    let row = |lines: &mut Vec<String>, entry: &SummaryEntry, with_details: bool| {
        let mut text = format!("  {}  {}", pad_right(&entry.id, id_width), pad_left(&entry.size, size_width));
        if with_details && !entry.message.is_empty() && (width == 0 || details_width >= 10) {
            text.push_str("  ");
            text.push_str(&limit_text(&entry.message, details_width));
        }
        lines.push(text.trim_end().to_string());
    };

    if !ready.is_empty() {
        heading(&mut lines, "Ready to clean");
        for entry in &ready {
            row(&mut lines, entry, false);
        }
    }
    if !report_only.is_empty() {
        heading(&mut lines, "Report only");
        for entry in &report_only {
            row(&mut lines, entry, true);
        }
    }
    for (title, section) in [("Skipped", &skipped), ("Problems", &problems)] {
        if section.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(title.to_string());
        for entry in section {
            let label = if title == "Problems" { format!("{} ({})", entry.id, entry.status) } else { entry.id.clone() };
            lines.push(format!("  {label}"));
            lines.extend(split_text(&entry.message, wrap, "    "));
        }
    }
    if show_not_found && !not_found.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        let ids: Vec<&str> = not_found.iter().map(|e| e.id.as_str()).collect();
        lines.extend(split_text(&format!("Not found: {}", ids.join(", ")), wrap, ""));
    }

    let total: u64 = ready.iter().filter_map(|e| e.bytes).sum();
    let unmeasured = ready.iter().filter(|e| e.bytes.is_none()).count();
    lines.push(String::new());
    if ready.is_empty() {
        lines.push("Nothing to clean.".to_string());
    } else {
        let mut note = "estimate".to_string();
        if unmeasured > 0 {
            note.push_str(&format!("; {} not measured", format_count(unmeasured, "target")));
        }
        lines.push(format!("Total: about {} ({note})", format_size_u64(Some(total))));
    }
    lines
}

/// The narrowest a name in the cleanup plan is shortened to; below it the
/// whole line is cut instead.
const MIN_PLAN_NAME_WIDTH: usize = 8;

/// What is about to be cleaned, shown before confirmation: one row per target
/// (name, estimate, risk; no ID, so it reads well for non-technical users).
/// Only High-risk targets repeat their description, since the analysis report
/// above already gave the details. A name too long for the window is
/// shortened so the size and risk stay visible.
pub fn format_cleanup_plan(targets: &[&dyn Target], analysis: &[TargetResult], width: usize) -> Vec<String> {
    let mut total = 0u64;
    let mut unmeasured = 0;
    let rows: Vec<(String, String, String, String)> = targets
        .iter()
        .map(|t| {
            let bytes = analysis.iter().find(|r| r.target_id == t.meta().id).and_then(|r| r.estimated_bytes);
            match bytes {
                Some(b) => total += b,
                None => unmeasured += 1,
            }
            let meta = t.meta();
            (
                meta.name.clone(),
                if bytes.is_none() { "?".to_string() } else { format_size_u64(bytes) },
                meta.risk.to_string(),
                if meta.risk == crate::model::Risk::High { meta.description.clone() } else { String::new() },
            )
        })
        .collect();

    let mut about = format!("about {}", format_size_u64(Some(total)));
    if unmeasured > 0 {
        about.push_str(&format!(", plus {} of unknown size", format_count(unmeasured, "target")));
    }
    let mut lines = vec![format!("Resik will clean {} ({about}):", format_count(targets.len(), "target"))];
    let size_width = rows.iter().map(|r| char_len(&r.1)).max().unwrap_or(0);
    let risk_width = rows.iter().map(|r| char_len(&r.2)).max().unwrap_or(0);
    let mut name_width = rows.iter().map(|r| char_len(&r.0)).max().unwrap_or(0);
    if width > 0 {
        // The line must stay shorter than the window: 2 + name + 2 + size + 2 + risk.
        let room = (width - 1).saturating_sub(6 + size_width + risk_width);
        if room < name_width {
            name_width = room.max(MIN_PLAN_NAME_WIDTH);
        }
    }
    for (name, size, risk, detail) in &rows {
        let mut line = format!(
            "  {}  {}  {risk}",
            pad_right(&limit_text(name, name_width), name_width),
            pad_left(size, size_width)
        );
        if width > 4 && char_len(&line) > width - 1 {
            line = format!("{}...", take_chars(&line, width - 4));
        }
        lines.push(line.trim_end().to_string());
        if !detail.is_empty() {
            lines.extend(split_text(detail, width as i64 - 1, "      "));
        }
    }
    lines
}

/// True for cleanup details that only repeat what Resik printed while
/// cleaning (the command it ran, the folder it emptied).
pub fn is_routine_detail(text: &str) -> bool {
    if text.starts_with("Ran: ") || text == "Emptied the Recycle Bin." {
        return true;
    }
    let Some(rest) = text.strip_prefix("Deleted ") else { return false };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && rest[digits..].strip_prefix(" file(s) in ").is_some_and(|tail| !tail.contains(';'))
}

struct CleanupEntry<'a> {
    id: String,
    name: String,
    bytes: Option<i64>,
    removed: String,
    free: String,
    status: Status,
    message: String,
    result: &'a TargetResult,
}

/// The cleanup report, laid out like the analysis report: cleaned targets
/// sorted by what was removed, then partly cleaned, failed, and skipped
/// targets with their details.
pub fn format_cleanup_summary(results: &[TargetResult], targets: &[&dyn Target], width: usize) -> Vec<String> {
    if results.is_empty() {
        return vec!["No results.".to_string()];
    }
    let entries: Vec<CleanupEntry> = results
        .iter()
        .map(|r| {
            let mut message = display(&r.message);
            if r.status == Status::Success && is_routine_detail(&r.message) {
                message.clear();
            }
            CleanupEntry {
                id: r.target_id.clone(),
                name: find_target(targets, &r.target_id).map(|t| t.meta().name.clone()).unwrap_or_default(),
                bytes: r.measured_bytes,
                removed: if r.measured_bytes.is_none() { "?".to_string() } else { format_size(r.measured_bytes) },
                free: if r.free_space_change_bytes.is_none() {
                    "?".to_string()
                } else {
                    format_size(r.free_space_change_bytes)
                },
                status: r.status,
                message,
                result: r,
            }
        })
        .collect();

    let by_size =
        |a: &&CleanupEntry, b: &&CleanupEntry| a.bytes.is_none().cmp(&b.bytes.is_none()).then(b.bytes.cmp(&a.bytes));
    let mut cleaned: Vec<&CleanupEntry> = entries.iter().filter(|e| e.status == Status::Success).collect();
    cleaned.sort_by(by_size);
    let mut partly: Vec<&CleanupEntry> = entries.iter().filter(|e| e.status == Status::PartialSuccess).collect();
    partly.sort_by(by_size);
    let failed: Vec<&CleanupEntry> = entries.iter().filter(|e| e.status == Status::Failed).collect();
    let other: Vec<&CleanupEntry> = entries
        .iter()
        .filter(|e| !matches!(e.status, Status::Success | Status::PartialSuccess | Status::Failed))
        .collect();

    let id_width = entries.iter().map(|e| char_len(&e.id)).max().unwrap_or(0);
    let name_width = entries.iter().map(|e| char_len(&e.name)).max().unwrap_or(0).min(30);
    let mut removed_width = "Removed".len();
    let mut free_width = "Free space".len();
    for entry in cleaned.iter().chain(partly.iter()) {
        removed_width = removed_width.max(char_len(&entry.removed));
        free_width = free_width.max(char_len(&entry.free));
    }
    let label = |entry: &CleanupEntry| {
        let name = if name_width > 0 {
            format!("  {}", pad_right(&limit_text(&entry.name, name_width), name_width))
        } else {
            String::new()
        };
        format!("  {}{name}", pad_right(&entry.id, id_width))
    };
    let wrap = width as i64 - 1;

    let mut lines: Vec<String> = Vec::new();
    for (title, section) in [("Cleaned", &cleaned), ("Partly cleaned", &partly)] {
        if section.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        let left = pad_right(title, 2 + id_width + if name_width > 0 { 2 + name_width } else { 0 });
        lines.push(format!("{left}  {}  {}", pad_left("Removed", removed_width), pad_left("Free space", free_width)));
        for entry in section.iter() {
            lines.push(format!(
                "{}  {}  {}",
                label(entry),
                pad_left(&entry.removed, removed_width),
                pad_left(&entry.free, free_width)
            ));
            lines.extend(split_text(&entry.message, wrap, "    "));
        }
    }
    for (title, section) in [("Failed", &failed), ("Not cleaned", &other)] {
        if section.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(title.to_string());
        for entry in section.iter() {
            lines.push(label(entry).trim_end().to_string());
            lines.extend(split_text(&entry.message, wrap, "    "));
        }
    }

    lines.push(String::new());
    if cleaned.is_empty() && partly.is_empty() {
        lines.push("Nothing was cleaned.".to_string());
        return lines;
    }
    let counted: Vec<&CleanupEntry> = entries
        .iter()
        .filter(|e| {
            e.result.operation == Operation::Clean
                && matches!(e.status, Status::Success | Status::PartialSuccess | Status::Failed)
        })
        .collect();
    let measured_total: i64 = counted.iter().filter_map(|e| e.result.measured_bytes).sum();
    let unmeasured = counted.iter().filter(|e| e.result.measured_bytes.is_none()).count();
    let free_total: i64 = counted.iter().filter_map(|e| e.result.free_space_change_bytes).sum();
    let free_unmeasured = counted.iter().filter(|e| e.result.free_space_change_bytes.is_none()).count();

    let mut total = format!("Measured cache reduction:  {}", format_size(Some(measured_total)));
    if unmeasured > 0 {
        total.push_str(&format!(" ({} not measured)", format_count(unmeasured, "target")));
    }
    lines.push(total);
    let mut free = format!("Change in free disk space: {}", format_size(Some(free_total)));
    if free_unmeasured > 0 {
        free.push_str(&format!(" ({} not measured)", format_count(free_unmeasured, "target")));
    }
    lines.push(free);
    lines.extend(split_text(
        "The two can differ: other programs also write to the disk, and hard-linked files stay on it.",
        wrap,
        "",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::testing::FakeTarget;
    use crate::model::{Risk, TargetMeta};

    fn analyzed(id: &str, status: Status, bytes: Option<u64>, message: &str) -> TargetResult {
        let mut r = TargetResult::new(id, Operation::Analyze, status, message);
        r.estimated_bytes = bytes;
        r
    }

    fn cleaned(id: &str, status: Status, measured: Option<i64>, free: Option<i64>, message: &str) -> TargetResult {
        let mut r = TargetResult::new(id, Operation::Clean, status, message);
        r.measured_bytes = measured;
        r.free_space_change_bytes = free;
        r
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(None), "n/a");
        assert_eq!(format_size(Some(0)), "0 B");
        assert_eq!(format_size(Some(1023)), "1023 B");
        assert_eq!(format_size(Some(1024)), "1.0 KB");
        assert_eq!(format_size(Some(1280)), "1.3 KB");
        assert_eq!(format_size(Some(1536 * 1024)), "1.5 MB");
        assert_eq!(format_size(Some(-2048)), "-2.0 KB");
        assert_eq!(format_size(Some(5 * 1024_i64.pow(5))), "5120.0 TB");
    }

    #[test]
    fn counts() {
        assert_eq!(format_count(1, "target"), "1 target");
        assert_eq!(format_count(0, "target"), "0 targets");
    }

    #[test]
    fn drive_space_lines() {
        let drives = vec![
            DriveSpace {
                name: "C:".into(),
                free_bytes: 50 * 1024 * 1024 * 1024,
                total_bytes: 200 * 1024 * 1024 * 1024,
            },
            DriveSpace { name: "D:".into(), free_bytes: 512, total_bytes: 1024 },
        ];
        assert_eq!(
            format_drive_space(&drives, "Free space:"),
            vec!["Free space:", "  C:  50.0 GB free of 200.0 GB (25%)", "  D:    512 B free of   1.0 KB (50%)"]
        );
        assert!(format_drive_space(&[], "Free space:").is_empty());
    }

    #[test]
    fn display_text_shortens_profile_paths() {
        let p = r"C:\Users\me";
        assert_eq!(display_text(r"Deleted in C:\Users\me\AppData\x", p), r"Deleted in ~\AppData\x");
        assert_eq!(display_text(r"c:\users\ME", p), "~");
        assert_eq!(display_text(r"(C:\Users\me) and C:\Users\me, x", p), "(~) and ~, x");
        assert_eq!(display_text(r"C:\Users\meow", p), r"C:\Users\meow");
        assert_eq!(display_text(r"D:\C:\Users\me", p), r"D:\C:\Users\me");
        assert_eq!(display_text("", p), "");
    }

    #[test]
    fn limits_and_wraps_text() {
        assert_eq!(limit_text("abcdef", 0), "abcdef");
        assert_eq!(limit_text("abcdef", 5), "ab...");
        assert_eq!(limit_text("abcdef", 3), "abc");
        assert_eq!(split_text("one two three four", 13, "  "), vec!["  one two", "  three four"]);
        assert_eq!(split_text("abcdefghijklmnop", 12, ""), vec!["abcdefghijkl", "mnop"]);
        assert_eq!(split_text("short", -1, "  "), vec!["  short"]);
        assert!(split_text("", 40, "  ").is_empty());
    }

    #[test]
    fn routine_details() {
        assert!(is_routine_detail("Ran: uv cache clean"));
        assert!(is_routine_detail(r"Deleted 12 file(s) in C:\x"));
        assert!(is_routine_detail("Emptied the Recycle Bin."));
        assert!(!is_routine_detail(r"Deleted 12 file(s) in C:\x; 1 item(s) could not be deleted"));
        assert!(!is_routine_detail("Deleted file(s) in x"));
    }

    #[test]
    fn summary_groups_and_sorts() {
        let report = FakeTarget::new("gradle", None).analysis_only();
        let first = FakeTarget::new("windows-update", None).with_meta(|m| m.list_first());
        let small = FakeTarget::new("pip", Some(100));
        let big = FakeTarget::new("uv", Some(2048));
        let unknown = FakeTarget::new("choco", None);
        let targets: Vec<&dyn Target> = vec![&report, &first, &small, &big, &unknown];
        let results = vec![
            analyzed("gradle", Status::AnalysisOnly, Some(4096), "Clean by hand."),
            analyzed("pip", Status::AnalysisOnly, Some(100), ""),
            analyzed("choco", Status::AnalysisOnly, None, ""),
            analyzed("uv", Status::AnalysisOnly, Some(2048), ""),
            analyzed("windows-update", Status::AnalysisOnly, None, ""),
            analyzed("npm", Status::Skipped, None, "Not detected: npm was not found on PATH."),
            analyzed("conda", Status::Skipped, None, "Needs administrator rights."),
            analyzed("bun", Status::Failed, None, "Analysis failed: boom"),
        ];
        let lines = format_summary(&results, &targets, 0, true);
        assert_eq!(
            lines,
            // The output of the PowerShell version's Format-ResikSummary.
            vec![
                "Ready to clean      Size",
                "  windows-update       ?",
                "  uv              2.0 KB",
                "  pip              100 B",
                "  choco                ?",
                "",
                "Report only         Size",
                "  gradle          4.0 KB  Clean by hand.",
                "",
                "Skipped",
                "  conda",
                "    Needs administrator rights.",
                "",
                "Problems",
                "  bun (Failed)",
                "    Analysis failed: boom",
                "",
                "Not found: npm",
                "",
                "Total: about 2.1 KB (estimate; 2 targets not measured)",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
        );
        let lines = format_summary(&results, &targets, 0, false);
        assert!(!lines.iter().any(|l| l.contains("Not found")));
    }

    #[test]
    fn summary_hides_details_in_narrow_windows() {
        let report = FakeTarget::new("gradle", None).analysis_only();
        let targets: Vec<&dyn Target> = vec![&report];
        let results = vec![analyzed("gradle", Status::AnalysisOnly, Some(1), "A long note about cleaning by hand.")];
        // The output of the PowerShell version's Format-ResikSummary.
        assert_eq!(
            format_summary(&results, &targets, 30, false),
            vec!["Report only     Size", "  gradle         1 B", "", "Nothing to clean."]
        );
        assert_eq!(
            format_summary(&results, &targets, 40, false),
            vec!["Report only     Size", "  gradle         1 B  A long note ab...", "", "Nothing to clean."]
        );
    }

    #[test]
    fn nothing_to_clean() {
        let results = vec![analyzed("npm", Status::Skipped, None, "Not detected: no npm.")];
        assert_eq!(format_summary(&results, &[], 0, false), vec!["", "Nothing to clean."]);
        assert_eq!(format_summary(&[], &[], 0, false), vec!["No results."]);
    }

    #[test]
    fn cleanup_plan() {
        let uv = FakeTarget::new("uv", Some(2048));
        let bin = FakeTarget::new("recycle-bin", None).with_meta(|m| TargetMeta {
            risk: Risk::High,
            name: "Recycle Bin".into(),
            description: "Deletes everything in the Recycle Bin.".into(),
            ..m
        });
        let targets: Vec<&dyn Target> = vec![&uv, &bin];
        let analysis = vec![
            analyzed("uv", Status::AnalysisOnly, Some(2048), ""),
            analyzed("recycle-bin", Status::AnalysisOnly, None, ""),
        ];
        assert_eq!(
            format_cleanup_plan(&targets, &analysis, 0),
            vec![
                "Resik will clean 2 targets (about 2.0 KB, plus 1 target of unknown size):",
                "  Fake uv      2.0 KB  Low",
                "  Recycle Bin       ?  High",
                "      Deletes everything in the Recycle Bin.",
            ]
        );
        // A narrow window shortens the name and keeps the size and risk.
        assert_eq!(
            format_cleanup_plan(&targets, &analysis, 25),
            vec![
                "Resik will clean 2 targets (about 2.0 KB, plus 1 target of unknown size):",
                "  Fake uv   2.0 KB  Low",
                "  Recyc...       ?  High",
                "      Deletes everything",
                "      in the Recycle",
                "      Bin.",
            ]
        );
        // Below the narrowest name, the whole line is cut.
        assert_eq!(format_cleanup_plan(&targets, &analysis, 20)[2], "  Recyc...      ...");
    }

    #[test]
    fn cleanup_summary() {
        let a = FakeTarget::new("uv", None);
        let b = FakeTarget::new("pip", None);
        let c = FakeTarget::new("npm", None);
        let d = FakeTarget::new("bun", None);
        let targets: Vec<&dyn Target> = vec![&a, &b, &c, &d];
        let results = vec![
            cleaned("uv", Status::Success, Some(1024), Some(2048), "Ran: uv cache clean"),
            cleaned("pip", Status::PartialSuccess, Some(10), None, "Some files in use."),
            cleaned("npm", Status::Failed, None, None, "npm exited with code 1."),
            cleaned("bun", Status::Skipped, None, None, "Nothing was selected."),
        ];
        assert_eq!(
            format_cleanup_summary(&results, &targets, 0),
            // The output of the PowerShell version's Format-ResikCleanupSummary.
            vec![
                "Cleaned          Removed  Free space",
                "  uv   Fake uv    1.0 KB      2.0 KB",
                "",
                "Partly cleaned   Removed  Free space",
                "  pip  Fake pip     10 B           ?",
                "    Some files in use.",
                "",
                "Failed",
                "  npm  Fake npm",
                "    npm exited with code 1.",
                "",
                "Not cleaned",
                "  bun  Fake bun",
                "    Nothing was selected.",
                "",
                "Measured cache reduction:  1.0 KB (1 target not measured)",
                "Change in free disk space: 2.0 KB (2 targets not measured)",
                "The two can differ: other programs also write to the disk, and hard-linked files stay on it.",
            ]
        );
        let none = vec![cleaned("npm", Status::Failed, None, None, "x")];
        assert_eq!(format_cleanup_summary(&none, &targets, 0).last().unwrap(), "Nothing was cleaned.");
    }
}
