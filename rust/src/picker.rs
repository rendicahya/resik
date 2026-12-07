//! Interactive target selection (TargetPicker.ps1).
//!
//! The picker is split into testable parts: `new_state` builds the list,
//! `apply` applies a command, and `format_screen` returns the lines to draw.
//! Only `ConsoleScreen` touches the console; `show` draws through the
//! `Screen` trait, so tests use `testing::FakeScreen`.
//!
//! Keys: Up/Down move, Space toggles, A selects all, N selects none, Enter
//! confirms, Q or Escape cancels. When the console reports mouse events, a
//! left click toggles the row under it and the wheel moves the cursor.
//! Terminals without key input get a numbered list instead
//! (`numbered_selection`).
//!
//! Targets with the same group (the parts of one browser) are listed under a
//! heading row; toggling the heading toggles its parts. `PickerState::items`
//! holds the targets in display order, `rows` the drawn rows, and `cursor`
//! indexes `rows`.

use std::cmp::Reverse;
use std::io::Write;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};

use crate::console::Host;
use crate::model::{Status, Target, TargetMeta, TargetResult};
use crate::report::{self, AnalysisGroup};
use crate::util::{char_len, pad_left, pad_right};
use crate::win;

/// How the user can pick targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerMode {
    /// Nobody can answer (input redirected or no interactive session).
    #[default]
    None,
    /// Typed numbers, for terminals without key input.
    Numbered,
    /// The full picker.
    Keys,
}

pub struct PickerItem<'a> {
    pub target: &'a dyn Target,
    /// Only targets that analyzed successfully and can be cleaned.
    pub selectable: bool,
    pub selected: bool,
    pub note: String,
    pub details: String,
    pub estimated_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Group,
    Item,
}

pub struct Row {
    pub kind: RowKind,
    /// The group's name; empty for an item row.
    pub name: String,
    /// Indexes into `PickerState::items`: the group's parts, or the item.
    pub members: Vec<usize>,
    /// 1 for the parts listed under a heading.
    pub indent: usize,
}

pub struct PickerState<'a> {
    pub items: Vec<PickerItem<'a>>,
    pub rows: Vec<Row>,
    pub cursor: usize,
    /// The first row drawn when the list is taller than the window.
    pub top: usize,
}

impl PickerState<'_> {
    /// The selected targets in display order.
    #[cfg(test)]
    pub fn selected_targets(&self) -> Vec<&dyn Target> {
        self.items.iter().filter(|i| i.selected).map(|i| i.target).collect()
    }
}

struct Candidate<'a> {
    item: PickerItem<'a>,
    rank: u8,
    list_first: bool,
    order: usize,
}

/// One item per target. Cleanable targets come first, largest first, after
/// `list_first` targets; tools that are not installed are left out. Nothing
/// is selected at first.
pub fn new_state<'a>(targets: &[&'a dyn Target], analysis: &[TargetResult]) -> PickerState<'a> {
    let mut candidates = Vec::new();
    for (order, &target) in targets.iter().enumerate() {
        let (group, note, details, estimate) = match analysis.iter().find(|r| r.target_id == target.meta().id) {
            None => (AnalysisGroup::Problem, "not analyzed".to_string(), String::new(), None),
            Some(result) => {
                let group = report::analysis_group(result, Some(target));
                let note = match group {
                    AnalysisGroup::Ready => String::new(),
                    AnalysisGroup::ReportOnly => report_only_note(target).to_string(),
                    AnalysisGroup::Skipped => "skipped".to_string(),
                    _ if result.status == Status::Failed => "analysis failed".to_string(),
                    _ => result.status.to_string(),
                };
                (group, note, report::display(&result.message), result.estimated_bytes)
            }
        };
        let rank = match group {
            AnalysisGroup::NotFound => continue,
            AnalysisGroup::Ready => 0,
            AnalysisGroup::ReportOnly => 1,
            AnalysisGroup::Skipped => 2,
            AnalysisGroup::Problem => 3,
        };
        candidates.push(Candidate {
            item: PickerItem {
                target,
                selectable: group == AnalysisGroup::Ready,
                selected: false,
                note,
                details,
                estimated_bytes: estimate,
            },
            rank,
            list_first: target.meta().list_first,
            order,
        });
    }

    // Targets that share a group (the parts of one browser) are kept together
    // under a heading row, in catalog order. The group is sorted as one entry,
    // by its best status and its total size.
    let mut entries: Vec<(String, Vec<Candidate>)> = Vec::new();
    for candidate in candidates {
        let group = candidate.item.target.meta().group.clone();
        if !group.is_empty()
            && let Some(entry) = entries.iter_mut().find(|e| e.0 == group)
        {
            entry.1.push(candidate);
            continue;
        }
        entries.push((group, vec![candidate]));
    }
    entries.sort_by_key(|(_, members)| {
        let total = total_bytes(members.iter().map(|m| m.item.estimated_bytes));
        (
            members.iter().map(|m| m.rank).min(),
            !members.iter().any(|m| m.list_first),
            total.is_none(),
            Reverse(total.unwrap_or(0)),
            members.iter().map(|m| m.order).min(),
        )
    });

    let mut items = Vec::new();
    let mut rows = Vec::new();
    for (name, members) in entries {
        let grouped = !name.is_empty() && members.len() > 1;
        let first = items.len();
        if grouped {
            rows.push(Row { kind: RowKind::Group, name, members: (first..first + members.len()).collect(), indent: 0 });
        }
        for member in members {
            rows.push(Row {
                kind: RowKind::Item,
                name: String::new(),
                members: vec![items.len()],
                indent: usize::from(grouped),
            });
            items.push(member.item);
        }
    }
    PickerState { items, rows, cursor: 0, top: 0 }
}

/// Why a target that was analyzed cannot be selected: it needs administrator
/// rights (its description says so), or Resik leaves it to be cleaned by hand
/// (analysis-only targets, and caches moved by a setting).
fn report_only_note(target: &dyn Target) -> &'static str {
    if target.meta().description.contains("Needs administrator rights") { "needs admin" } else { "clean manually" }
}

/// The sum of the sizes that are known, or `None` when none is.
fn total_bytes(sizes: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    sizes.fold(None, |total, size| match size {
        Some(size) => Some(total.unwrap_or(0).saturating_add(size)),
        None => total,
    })
}

/// Moves `top` as little as possible so the cursor row is among the
/// `visible` rows drawn from it, and no space is left empty below the list.
pub fn update_scroll(state: &mut PickerState, visible: usize) {
    let count = state.rows.len();
    if visible < 1 || count <= visible {
        state.top = 0;
        return;
    }
    let mut top = state.top;
    if state.cursor < top {
        top = state.cursor;
    }
    if state.cursor >= top + visible {
        top = state.cursor + 1 - visible;
    }
    state.top = top.min(count - visible);
}

/// Toggles one row. A group row selects every selectable part except those
/// that must be chosen one by one, or clears the group when they are all
/// selected already.
fn toggle_row(state: &mut PickerState, row: usize) {
    let row = &state.rows[row];
    if row.kind == RowKind::Item {
        let item = &mut state.items[row.members[0]];
        if item.selectable {
            item.selected = !item.selected;
        }
        return;
    }
    let eligible: Vec<usize> = row
        .members
        .iter()
        .copied()
        .filter(|&i| state.items[i].selectable && !state.items[i].target.meta().explicit_only)
        .collect();
    let select = eligible.iter().any(|&i| !state.items[i].selected);
    for &member in &row.members {
        if !select {
            state.items[member].selected = false;
        } else if eligible.contains(&member) {
            state.items[member].selected = true;
        }
    }
}

/// [x] when every selectable part is selected, [~] for some, [ ] for none,
/// and [-] when no part can be selected.
pub fn group_box(state: &PickerState, row: &Row) -> &'static str {
    let selectable: Vec<&PickerItem> =
        row.members.iter().map(|&i| &state.items[i]).filter(|item| item.selectable).collect();
    let selected = selectable.iter().filter(|item| item.selected).count();
    if selectable.is_empty() {
        "[-]"
    } else if selected == 0 {
        "[ ]"
    } else if selected == selectable.len() {
        "[x]"
    } else {
        "[~]"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Up,
    Down,
    Toggle,
    SelectAll,
    SelectNone,
    Confirm,
    Cancel,
    Other,
    /// Moves the cursor to a row (an index into `rows`, or `None` for a click
    /// outside the list) and toggles it.
    Click(Option<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerAction {
    Continue,
    Confirm,
    Cancel,
}

const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_UP: u16 = 0x26;
const VK_DOWN: u16 = 0x28;

/// Maps a key press (a virtual-key code and the character it typed) to a
/// picker command.
pub fn key_command(virtual_key: u16, character: u16) -> Command {
    match virtual_key {
        VK_UP => return Command::Up,
        VK_DOWN => return Command::Down,
        VK_SPACE => return Command::Toggle,
        VK_RETURN => return Command::Confirm,
        VK_ESCAPE => return Command::Cancel,
        _ => {}
    }
    match char::from_u32(u32::from(character)).map(|c| c.to_ascii_lowercase()) {
        Some('a') => Command::SelectAll,
        Some('n') => Command::SelectNone,
        Some('q') => Command::Cancel,
        _ => Command::Other,
    }
}

/// Applies a command to the state.
pub fn apply(state: &mut PickerState, command: Command) -> PickerAction {
    let count = state.rows.len();
    match command {
        Command::Click(row) => {
            if let Some(row) = row.filter(|&r| r < count) {
                state.cursor = row;
                toggle_row(state, row);
            }
        }
        Command::Up if count > 0 => state.cursor = (state.cursor + count - 1) % count,
        Command::Down if count > 0 => state.cursor = (state.cursor + 1) % count,
        Command::Toggle if count > 0 => toggle_row(state, state.cursor),
        Command::SelectAll => {
            for item in &mut state.items {
                if item.selectable && !item.target.meta().explicit_only {
                    item.selected = true;
                }
            }
        }
        Command::SelectNone => state.items.iter_mut().for_each(|item| item.selected = false),
        Command::Confirm => return PickerAction::Confirm,
        Command::Cancel => return PickerAction::Cancel,
        _ => {}
    }
    PickerAction::Continue
}

/// A target's row: name (indented under a heading), size, risk, note. The
/// target ID is left out: the name says what it is in plain words.
fn format_item_row(item: &PickerItem, name_width: usize, indent: usize) -> String {
    let meta = item.target.meta();
    let size = match item.estimated_bytes {
        Some(bytes) => report::format_size_u64(Some(bytes)),
        None if item.note.is_empty() => "?".to_string(),
        None => String::new(),
    };
    let margin = 2 * indent;
    let name =
        format!("{}{}", " ".repeat(margin), report::limit_text(&display_name(meta, indent), name_width - margin));
    format!(
        "{}  {}  {}  {}",
        pad_right(&name, name_width),
        pad_left(&size, 9),
        pad_right(&meta.risk.to_string(), 6),
        item.note
    )
    .trim_end()
    .to_string()
}

/// A target's name as the picker shows it. Under its group's heading the
/// group name is not repeated: "Google Chrome GPU shader cache" is listed as
/// "GPU shader cache" below "Google Chrome".
fn display_name(meta: &TargetMeta, indent: usize) -> String {
    let rest = if indent > 0 && !meta.group.is_empty() {
        meta.name.strip_prefix(meta.group.as_str()).and_then(|rest| rest.strip_prefix(' '))
    } else {
        None
    };
    match rest {
        Some(rest) if !rest.is_empty() => {
            let mut chars = rest.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        }
        _ => meta.name.clone(),
    }
}

/// A group heading: its name and the total size of its parts.
fn format_group_row(state: &PickerState, row: &Row, width: usize) -> String {
    let members: Vec<&PickerItem> = row.members.iter().map(|&i| &state.items[i]).collect();
    let size = match total_bytes(members.iter().map(|m| m.estimated_bytes)) {
        Some(total) => report::format_size_u64(Some(total)),
        None => String::new(),
    };
    let note = if members.iter().any(|m| m.selectable) { "" } else { members[0].note.as_str() };
    format!(
        "{}  {}  {}  {}",
        pad_right(&report::limit_text(&row.name, width), width),
        pad_left(&size, 9),
        pad_right("", 6),
        note
    )
    .trim_end()
    .to_string()
}

/// The width of the name column: the longest name (at most 34 characters,
/// with its indent), and at least as wide as the "Target" header.
fn layout(state: &PickerState) -> usize {
    let mut name_width = 6;
    for row in state.rows.iter().filter(|r| r.kind == RowKind::Item) {
        let meta = state.items[row.members[0]].target.meta();
        name_width = name_width.max((char_len(&display_name(meta, row.indent)) + 2 * row.indent).min(MAX_NAME_WIDTH));
    }
    name_width
}

const MAX_NAME_WIDTH: usize = 34;

/// Write-Host's foreground colors that the picker uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    White,
    DarkGray,
    Cyan,
    Green,
}

impl Color {
    /// The console's foreground attribute bits.
    fn attribute(self) -> u16 {
        match self {
            Color::White => 0x0F,
            Color::DarkGray => 0x08,
            Color::Cyan => 0x0B,
            Color::Green => 0x0A,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenLine {
    pub text: String,
    /// `None` for the default color.
    pub color: Option<Color>,
    /// The row a click on this line selects.
    pub row: Option<usize>,
}

/// The lines to draw. Every line is padded or cut to `width - 1` characters
/// so that redrawing in place never wraps, and the line count never changes.
/// With a `height` (0 draws every row), the screen has at most `height - 1`
/// lines, so drawing it never scrolls the window: when the rows do not fit,
/// only the rows around the cursor are drawn (`top`), and the blank lines
/// around the list say how many rows are hidden above and below. `mouse`:
/// the console reports clicks, so the help line mentions them.
pub fn format_screen(
    state: &mut PickerState,
    title: &str,
    width: usize,
    height: usize,
    mouse: bool,
) -> Vec<ScreenLine> {
    let limit = width.max(20) - 1;
    let mut lines = Vec::new();
    let mut add = |text: &str, color: Option<Color>, row: Option<usize>| {
        lines.push(ScreenLine { text: pad_right(&report::limit_text(text, limit), limit), color, row });
    };

    let name_width = layout(state);
    let header = format!("      {}  {}  Risk", pad_right("Target", name_width), pad_left("Size", 9));
    let help = if mouse {
        "Up/Down move   Space or click select   A all   N none   Enter confirm   Q cancel"
    } else {
        "Up/Down move   Space select   A all   N none   Enter confirm   Q cancel"
    };

    // Seven lines besides the rows: title, help, the line above the header,
    // header, the line below the rows, details, and the selected total.
    let count = state.rows.len();
    let visible = if height > 0 { count.min(height.saturating_sub(8).max(1)) } else { count };
    update_scroll(state, visible);
    let first = state.top;
    let last = first + visible;
    let above = if first > 0 { format!("  ^ {first} more above") } else { String::new() };
    let below = if last < count { format!("  v {} more below", count - last) } else { String::new() };

    add(title, Some(Color::White), None);
    add(help, Some(Color::DarkGray), None);
    add(&above, Some(Color::DarkGray), None);
    add(&header, Some(Color::DarkGray), None);

    for index in first..last {
        let row = &state.rows[index];
        let is_cursor = index == state.cursor;
        let pointer = if is_cursor { '>' } else { ' ' };
        let (box_text, text, color) = if row.kind == RowKind::Group {
            let box_text = group_box(state, row);
            let color = if is_cursor {
                Some(Color::Cyan)
            } else {
                match box_text {
                    "[-]" => Some(Color::DarkGray),
                    "[x]" => Some(Color::Green),
                    _ => Some(Color::White),
                }
            };
            (box_text, format_group_row(state, row, name_width), color)
        } else {
            let item = &state.items[row.members[0]];
            let box_text = if !item.selectable {
                "[-]"
            } else if item.selected {
                "[x]"
            } else {
                "[ ]"
            };
            let color = if is_cursor {
                Some(Color::Cyan)
            } else if !item.selectable {
                Some(Color::DarkGray)
            } else if item.selected {
                Some(Color::Green)
            } else {
                None
            };
            (box_text, format_item_row(item, name_width, row.indent), color)
        };
        add(&format!("{pointer} {box_text} {text}"), color, Some(index));
    }

    add(&below, Some(Color::DarkGray), None);
    let details = match state.rows.get(state.cursor) {
        None => String::new(),
        Some(row) if row.kind == RowKind::Group => {
            format!("Selecting {} selects all its parts except those that must be chosen one by one.", row.name)
        }
        Some(row) => state.items[row.members[0]].details.clone(),
    };
    add(&format!("  {details}"), Some(Color::DarkGray), None);

    let selected: Vec<&PickerItem> = state.items.iter().filter(|i| i.selected).collect();
    let total: u64 = selected.iter().filter_map(|i| i.estimated_bytes).sum();
    add(
        &format!(
            "  Selected: {}, about {}",
            report::format_count(selected.len(), "target"),
            report::format_size_u64(Some(total))
        ),
        None,
        None,
    );
    lines
}

/// What the picker reads: a command, or a click on a console buffer row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Command(Command),
    ClickAt(i64),
}

/// The console as the picker sees it.
pub trait Screen {
    /// The window width, at least 20.
    fn width(&self) -> usize;
    /// The window height in lines, or 0 when it cannot be read (then every
    /// row is drawn).
    fn height(&self) -> usize;
    /// The cursor's row in the console buffer.
    fn cursor_row(&self) -> i64;
    fn move_cursor(&mut self, row: i64);
    fn write_line(&mut self, text: &str, color: Option<Color>);
    /// True when clicks and the wheel are reported.
    fn mouse(&self) -> bool;
    /// Waits for a key press, a click, or a wheel turn.
    fn read(&mut self) -> Event;
}

/// Draws the picker and handles input until the user confirms or cancels.
/// Returns `Confirm` or `Cancel`; the selection is left in `state`.
pub fn show(state: &mut PickerState, title: &str, screen: &mut dyn Screen) -> PickerAction {
    let mut origin: Option<i64> = None;
    let mut drawn = 0;
    loop {
        let width = screen.width();
        let lines = format_screen(state, title, width, screen.height(), screen.mouse());
        if let Some(origin) = origin {
            screen.move_cursor(origin.max(0));
        }
        for line in &lines {
            screen.write_line(&line.text, line.color);
        }
        // A window made shorter draws fewer lines; blank the rest of the
        // previous drawing.
        let blank = " ".repeat(width.saturating_sub(1));
        for _ in lines.len()..drawn {
            screen.write_line(&blank, None);
        }
        drawn = drawn.max(lines.len());
        // Measured after every draw, because drawing can scroll the window.
        let top = screen.cursor_row() - drawn as i64;
        origin = Some(top);

        let command = match screen.read() {
            Event::Command(command) => command,
            // A click is in console rows; find the picker row drawn there.
            Event::ClickAt(y) => {
                let line = usize::try_from(y - top).ok();
                Command::Click(line.and_then(|l| lines.get(l)).and_then(|l| l.row))
            }
        };
        let action = apply(state, command);
        if action != PickerAction::Continue {
            return action;
        }
    }
}

// What the Ctrl+C handler restores while the picker runs; -1 when unset.
static SAVED_INPUT_MODE: AtomicI64 = AtomicI64::new(-1);
static SAVED_CURSOR_VISIBLE: AtomicI32 = AtomicI32::new(-1);
static SAVED_ATTRIBUTES: AtomicI32 = AtomicI32::new(-1);

fn restore_console() {
    if let Ok(mode) = u32::try_from(SAVED_INPUT_MODE.swap(-1, Ordering::SeqCst)) {
        win::set_console_input_mode(mode | win::ENABLE_EXTENDED_FLAGS);
    }
    let visible = SAVED_CURSOR_VISIBLE.swap(-1, Ordering::SeqCst);
    if visible >= 0 {
        win::set_console_cursor_visible(visible == 1);
    }
    if let Ok(attributes) = u16::try_from(SAVED_ATTRIBUTES.load(Ordering::SeqCst)) {
        win::set_console_text_attribute(attributes);
    }
}

unsafe extern "system" fn on_console_control(_event: u32) -> win::Bool {
    restore_console();
    // Let the next handler (and finally the default one) end Resik.
    0
}

/// The real console. Opening it hides the cursor and turns on mouse input
/// (with Quick Edit off, which would otherwise take clicks for text
/// selection); dropping it, or Ctrl+C, restores both.
pub struct ConsoleScreen {
    mouse: bool,
    attributes: Option<u16>,
}

impl ConsoleScreen {
    pub fn open() -> Self {
        static HANDLER: OnceLock<()> = OnceLock::new();
        HANDLER.get_or_init(|| win::add_control_handler(on_console_control));

        let attributes = win::console_text_attribute();
        SAVED_ATTRIBUTES.store(attributes.map_or(-1, i32::from), Ordering::SeqCst);
        if let Some(visible) = win::console_cursor_visible() {
            SAVED_CURSOR_VISIBLE.store(i32::from(visible), Ordering::SeqCst);
            win::set_console_cursor_visible(false);
        }
        let mut mouse = false;
        if let Some(mode) = win::console_input_mode() {
            let mouse_mode =
                (mode | win::ENABLE_MOUSE_INPUT | win::ENABLE_EXTENDED_FLAGS) & !win::ENABLE_QUICK_EDIT_MODE;
            SAVED_INPUT_MODE.store(i64::from(mode), Ordering::SeqCst);
            mouse = win::set_console_input_mode(mouse_mode);
            if !mouse {
                SAVED_INPUT_MODE.store(-1, Ordering::SeqCst);
            }
        }
        ConsoleScreen { mouse, attributes }
    }
}

impl Drop for ConsoleScreen {
    fn drop(&mut self) {
        restore_console();
        SAVED_ATTRIBUTES.store(-1, Ordering::SeqCst);
    }
}

impl Screen for ConsoleScreen {
    fn width(&self) -> usize {
        win::console_width().map_or(80, |w| w.max(20))
    }

    fn height(&self) -> usize {
        win::console_height().unwrap_or(0)
    }

    fn cursor_row(&self) -> i64 {
        win::console_cursor_row().unwrap_or(0)
    }

    fn move_cursor(&mut self, row: i64) {
        win::set_console_cursor_row(row);
    }

    fn write_line(&mut self, text: &str, color: Option<Color>) {
        let mut out = std::io::stdout().lock();
        match (color, self.attributes) {
            (Some(color), Some(attributes)) => {
                let _ = out.flush();
                win::set_console_text_attribute((attributes & !0x0F) | color.attribute());
                let _ = writeln!(out, "{text}");
                let _ = out.flush();
                win::set_console_text_attribute(attributes);
            }
            _ => {
                let _ = writeln!(out, "{text}");
                let _ = out.flush();
            }
        }
    }

    fn mouse(&self) -> bool {
        self.mouse
    }

    fn read(&mut self) -> Event {
        loop {
            // A short timeout, so Ctrl+C is noticed between reads.
            match win::read_console_input(100) {
                Err(()) => return Event::Command(Command::Cancel),
                Ok(Some(win::ConsoleInput::Key { virtual_key, character })) => {
                    return Event::Command(key_command(virtual_key, character));
                }
                Ok(Some(win::ConsoleInput::Wheel { delta })) if self.mouse => {
                    return Event::Command(if delta > 0 { Command::Up } else { Command::Down });
                }
                Ok(Some(win::ConsoleInput::Click { y })) if self.mouse => return Event::ClickAt(y),
                _ => {}
            }
        }
    }
}

/// The answer to the numbered list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NumberedAnswer {
    /// Zero-based indexes into the selectable items; `all` for "a".
    Select {
        indexes: Vec<usize>,
        all: bool,
    },
    Cancel,
    Invalid,
}

/// Parses "1,3" or "1 3", "a" or "all", or an empty answer to cancel.
pub fn parse_numbered(text: Option<&str>, count: usize) -> NumberedAnswer {
    let answer = text.unwrap_or("").trim().to_lowercase();
    if answer.is_empty() {
        return NumberedAnswer::Cancel;
    }
    if answer == "a" || answer == "all" {
        return NumberedAnswer::Select { indexes: (0..count).collect(), all: true };
    }
    let mut indexes = Vec::new();
    for part in answer.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        match part.parse::<i32>() {
            Ok(number) if number >= 1 && number as usize <= count => {
                let index = number as usize - 1;
                if !indexes.contains(&index) {
                    indexes.push(index);
                }
            }
            _ => return NumberedAnswer::Invalid,
        }
    }
    NumberedAnswer::Select { indexes, all: false }
}

/// The fallback picker for terminals without key input. Returns `Confirm`
/// or `Cancel`; the selection is left in `state`.
pub fn numbered_selection(state: &mut PickerState, title: &str, host: &mut dyn Host) -> PickerAction {
    host.write_line(title);
    host.write_line("");
    let name_width = layout(state);
    let mut number = 0;
    for row in &state.rows {
        if row.kind == RowKind::Group {
            host.write_line(&format!("     {}", format_group_row(state, row, name_width)));
            continue;
        }
        let item = &state.items[row.members[0]];
        let label = if item.selectable {
            number += 1;
            format!("{number:>3})")
        } else {
            "   -".to_string()
        };
        host.write_line(&format!("{label} {}", format_item_row(item, name_width, row.indent)));
    }
    host.write_line("");
    let selectable: Vec<usize> = (0..state.items.len()).filter(|&i| state.items[i].selectable).collect();
    if selectable.is_empty() {
        return PickerAction::Confirm;
    }

    loop {
        let answer = host.read_line("Numbers to select (for example 1,3), \"a\" for all, or Enter to cancel");
        let Some(answer) = answer else { return PickerAction::Cancel };
        match parse_numbered(Some(&answer), selectable.len()) {
            NumberedAnswer::Cancel => return PickerAction::Cancel,
            NumberedAnswer::Invalid => {
                host.write_line(&format!(
                    "Enter numbers from 1 to {}, separated by commas or spaces.",
                    selectable.len()
                ));
            }
            NumberedAnswer::Select { indexes, all } => {
                for index in indexes {
                    let item = &mut state.items[selectable[index]];
                    // "a" leaves out targets that must be chosen one by one.
                    if all && item.target.meta().explicit_only {
                        continue;
                    }
                    item.selected = true;
                }
                return PickerAction::Confirm;
            }
        }
    }
}

/// The user's choice: cancelled, or the selected targets in display order.
pub struct Choice<'a> {
    pub cancelled: bool,
    pub targets: Vec<&'a dyn Target>,
}

/// Lets the user pick targets with the keys (`Keys`) or by number.
pub fn select<'a>(
    targets: &[&'a dyn Target],
    analysis: &[TargetResult],
    mode: PickerMode,
    dry_run: bool,
    host: &mut dyn Host,
) -> Choice<'a> {
    let mut state = new_state(targets, analysis);
    let title = if dry_run {
        "Select targets to analyze (dry run; nothing will be changed)"
    } else {
        "Select targets to clean"
    };
    let action = if mode == PickerMode::Keys {
        host.show_picker(&mut state, title)
    } else {
        numbered_selection(&mut state, title, host)
    };
    let selected = state.items.iter().filter(|i| i.selected).map(|i| i.target).collect();
    Choice { cancelled: action == PickerAction::Cancel, targets: selected }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::collections::VecDeque;

    /// A console that records what is drawn and answers from a list of
    /// events; when they run out, it cancels.
    pub struct FakeScreen {
        pub width: usize,
        pub height: usize,
        pub cursor_row: i64,
        pub mouse: bool,
        pub events: VecDeque<Event>,
        pub moves: Vec<i64>,
        pub lines: Vec<String>,
        /// The window is resized to this height after the first read.
        pub height_after_read: Option<usize>,
    }

    impl Default for FakeScreen {
        fn default() -> Self {
            FakeScreen {
                width: 100,
                height: 0,
                cursor_row: 50,
                mouse: false,
                events: VecDeque::new(),
                moves: Vec::new(),
                lines: Vec::new(),
                height_after_read: None,
            }
        }
    }

    impl FakeScreen {
        pub fn with_commands(commands: &[Command]) -> Self {
            FakeScreen { events: commands.iter().map(|&c| Event::Command(c)).collect(), ..Default::default() }
        }
    }

    impl Screen for FakeScreen {
        fn width(&self) -> usize {
            self.width
        }
        fn height(&self) -> usize {
            self.height
        }
        fn cursor_row(&self) -> i64 {
            self.cursor_row
        }
        fn move_cursor(&mut self, row: i64) {
            self.moves.push(row);
        }
        fn write_line(&mut self, text: &str, _color: Option<Color>) {
            self.lines.push(text.to_string());
        }
        fn mouse(&self) -> bool {
            self.mouse
        }
        fn read(&mut self) -> Event {
            if let Some(height) = self.height_after_read.take() {
                self.height = height;
            }
            self.events.pop_front().unwrap_or(Event::Command(Command::Cancel))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::FakeScreen;
    use super::*;
    use crate::console::testing::TestHost;
    use crate::model::testing::FakeTarget;
    use crate::model::{Category, Operation, Risk, TargetMeta};

    fn result(id: &str, status: Status, bytes: Option<u64>, message: &str) -> TargetResult {
        TargetResult { estimated_bytes: bytes, ..TargetResult::new(id, Operation::Analyze, status, message) }
    }

    fn refs(targets: &[FakeTarget]) -> Vec<&dyn Target> {
        targets.iter().map(|t| t as &dyn Target).collect()
    }

    /// 'uv' (cleanable, 2 KB), 'scoop' (not found), 'pip' (cleanable, 1 KB),
    /// 'conda' (analysis only).
    fn basic_targets() -> (Vec<FakeTarget>, Vec<TargetResult>) {
        let targets = vec![
            FakeTarget::new("uv", None),
            FakeTarget::new("scoop", None),
            FakeTarget::new("pip", None),
            FakeTarget::new("conda", None).analysis_only(),
        ];
        let analysis = vec![
            result("uv", Status::AnalysisOnly, Some(2048), "C:\\uv\\cache"),
            result("scoop", Status::Skipped, None, "Not detected: scoop was not found on PATH."),
            result("pip", Status::AnalysisOnly, Some(1024), ""),
            result("conda", Status::AnalysisOnly, Some(4096), ""),
        ];
        (targets, analysis)
    }

    /// 'uv' (2 KB), a group 'B' of 'b-cache' (1 KB), 'b-code' (3 KB), and
    /// the explicit-only 'b-sw' (512 B), and 'pip' (1 KB).
    fn grouped_targets() -> (Vec<FakeTarget>, Vec<TargetResult>) {
        let group = |m: TargetMeta| m.group("B");
        let targets = vec![
            FakeTarget::new("uv", None),
            FakeTarget::new("b-cache", None).with_meta(group),
            FakeTarget::new("b-code", None).with_meta(group),
            FakeTarget::new("b-sw", None).with_meta(|m| m.group("B").explicit_only()),
            FakeTarget::new("pip", None),
        ];
        let analysis = [("uv", 2048), ("b-cache", 1024), ("b-code", 3072), ("b-sw", 512), ("pip", 1024)]
            .iter()
            .map(|&(id, bytes)| result(id, Status::AnalysisOnly, Some(bytes), ""))
            .collect();
        (targets, analysis)
    }

    fn ids(state: &PickerState) -> Vec<String> {
        state.items.iter().map(|i| i.target.meta().id.clone()).collect()
    }

    fn selected(state: &PickerState) -> Vec<String> {
        state.selected_targets().iter().map(|t| t.meta().id.clone()).collect()
    }

    fn texts(lines: &[ScreenLine]) -> Vec<String> {
        lines.iter().map(|l| l.text.trim_end().to_string()).collect()
    }

    fn drawn_rows(lines: &[ScreenLine]) -> Vec<usize> {
        lines.iter().filter_map(|l| l.row).collect()
    }

    #[test]
    fn keeps_a_group_together_in_catalog_order_sorted_by_its_total_size() {
        let (targets, analysis) = grouped_targets();
        let state = new_state(&refs(&targets), &analysis);
        assert_eq!(ids(&state), ["b-cache", "b-code", "b-sw", "uv", "pip"]);
        let kinds: Vec<RowKind> = state.rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [RowKind::Group, RowKind::Item, RowKind::Item, RowKind::Item, RowKind::Item, RowKind::Item]);
        assert_eq!(state.rows[0].name, "B");
        let indents: Vec<usize> = state.rows.iter().map(|r| r.indent).collect();
        assert_eq!(indents, [0, 1, 1, 1, 0, 0]);
    }

    #[test]
    fn puts_a_list_first_target_first_among_the_cleanable_ones() {
        let targets = vec![
            FakeTarget::new("big", None),
            FakeTarget::new("update", None).with_meta(|m| m.list_first()),
            FakeTarget::new("report", None).analysis_only().with_meta(|m| m.list_first()),
        ];
        let analysis = vec![
            result("big", Status::AnalysisOnly, Some(4096), ""),
            result("update", Status::AnalysisOnly, None, ""),
            result("report", Status::AnalysisOnly, Some(8192), ""),
        ];
        let state = new_state(&refs(&targets), &analysis);
        assert_eq!(ids(&state), ["update", "big", "report"]);
    }

    #[test]
    fn shows_a_group_of_one_target_as_a_plain_row() {
        let targets = vec![FakeTarget::new("x", None).with_meta(|m| m.group("X"))];
        let state = new_state(&refs(&targets), &[result("x", Status::AnalysisOnly, None, "")]);
        assert_eq!(state.rows.len(), 1);
        assert_eq!((state.rows[0].kind, state.rows[0].indent), (RowKind::Item, 0));
    }

    #[test]
    fn heading_selects_every_part_but_explicit_only_ones_then_clears_them() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        apply(&mut state, Command::Toggle);
        assert_eq!(selected(&state), ["b-cache", "b-code"]);
        assert_eq!(group_box(&state, &state.rows[0]), "[~]");

        apply(&mut state, Command::Toggle);
        assert!(selected(&state).is_empty());
        assert_eq!(group_box(&state, &state.rows[0]), "[ ]");
    }

    #[test]
    fn shows_x_when_every_part_is_selected_and_clears_them_from_the_heading() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        for item in &mut state.items {
            if item.target.meta().group == "B" {
                item.selected = true;
            }
        }
        assert_eq!(group_box(&state, &state.rows[0]), "[x]");
        apply(&mut state, Command::Toggle);
        assert!(selected(&state).is_empty());
    }

    #[test]
    fn draws_the_heading_with_the_total_size_and_indents_its_parts() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        state.cursor = 2;
        let text = texts(&format_screen(&mut state, "Select targets to clean", 100, 0, false));
        assert_eq!(
            text[3..10],
            [
                "      Target               Size  Risk",
                "  [ ] B                  4.5 KB",
                "  [ ]   Fake b-cache     1.0 KB  Low",
                "> [ ]   Fake b-code      3.0 KB  Low",
                "  [ ]   Fake b-sw         512 B  Low",
                "  [ ] Fake uv            2.0 KB  Low",
                "  [ ] Fake pip           1.0 KB  Low",
            ]
        );
    }

    #[test]
    fn explains_the_heading_in_the_details_line() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let text = texts(&format_screen(&mut state, "t", 200, 0, false));
        assert_eq!(
            text[text.len() - 2],
            "  Selecting B selects all its parts except those that must be chosen one by one."
        );
    }

    #[test]
    fn lists_headings_without_numbers_in_the_numbered_fallback() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let mut host = TestHost::interactive(&["2"]);
        assert_eq!(numbered_selection(&mut state, "Select targets to clean", &mut host), PickerAction::Confirm);
        assert_eq!(selected(&state), ["b-code"]);
        assert!(host.out.iter().any(|l| l.starts_with("     B ")));
        assert!(host.out.iter().any(|l| l.starts_with("  2)   Fake b-code ")));
    }

    #[test]
    fn a_click_moves_the_cursor_to_the_row_and_toggles_it() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        assert_eq!(apply(&mut state, Command::Click(Some(4))), PickerAction::Continue);
        assert_eq!(state.cursor, 4);
        assert_eq!(selected(&state), ["uv"]);
    }

    #[test]
    fn ignores_a_click_outside_the_list() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        apply(&mut state, Command::Click(None));
        apply(&mut state, Command::Click(Some(99)));
        assert_eq!(state.cursor, 0);
        assert!(selected(&state).is_empty());
    }

    #[test]
    fn marks_which_row_each_screen_line_selects() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let rows: Vec<Option<usize>> = format_screen(&mut state, "t", 80, 0, false).iter().map(|l| l.row).collect();
        assert_eq!(rows, [None, None, None, None, Some(0), Some(1), Some(2), None, None, None]);
    }

    #[test]
    fn only_cleanable_analyzed_targets_are_selectable_and_nothing_is_selected() {
        let (targets, analysis) = basic_targets();
        let state = new_state(&refs(&targets), &analysis);
        let selectable: Vec<bool> = state.items.iter().map(|i| i.selectable).collect();
        assert_eq!(selectable, [true, true, false]);
        assert!(selected(&state).is_empty());
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn lists_cleanable_targets_by_size_then_report_only_ones_without_missing_tools() {
        let (targets, analysis) = basic_targets();
        let state = new_state(&refs(&targets), &analysis);
        assert_eq!(ids(&state), ["uv", "pip", "conda"]);
        assert_eq!(state.items[2].note, "clean manually");
        assert_eq!(state.items[0].note, "");
        assert_eq!(state.items[0].details, "C:\\uv\\cache");
    }

    #[test]
    fn says_a_target_needs_administrator_rights_when_its_description_does() {
        let mut target = FakeTarget::new("logs", Some(1)).analysis_only();
        target.meta.description = "Deletes old logs. Needs administrator rights.".to_string();
        let targets = vec![target];
        let state = new_state(&refs(&targets), &[result("logs", Status::AnalysisOnly, Some(1), "")]);
        assert!(!state.items[0].selectable);
        assert_eq!(state.items[0].note, "needs admin");
    }

    #[test]
    fn does_not_repeat_the_group_name_under_its_heading() {
        let meta = |name: &str| TargetMeta::new("x", name, Category::Apps, Risk::Low, "d").group("Google Chrome");
        assert_eq!(display_name(&meta("Google Chrome GPU shader cache"), 1), "GPU shader cache");
        assert_eq!(display_name(&meta("Google Chrome cached images and files"), 1), "Cached images and files");
        // Outside a heading (a group of one), and when the name does not
        // start with the group's name, the whole name is shown.
        assert_eq!(display_name(&meta("Google Chrome GPU shader cache"), 0), "Google Chrome GPU shader cache");
        assert_eq!(display_name(&meta("Google Chromebook cache"), 1), "Google Chromebook cache");
        assert_eq!(display_name(&meta("Google Chrome"), 1), "Google Chrome");
    }

    #[test]
    fn shortens_a_long_name_to_the_column_keeping_its_indent() {
        let mut target = FakeTarget::new("long", Some(1));
        target.meta.name = "A very long target name that goes on and on".to_string();
        let targets = vec![target];
        let mut state = new_state(&refs(&targets), &[result("long", Status::AnalysisOnly, Some(1), "")]);
        let text = texts(&format_screen(&mut state, "t", 100, 0, false));
        assert_eq!(text[4], "> [ ] A very long target name that go...        1 B  Low");
        assert_eq!(
            format_item_row(&state.items[0], MAX_NAME_WIDTH, 1),
            "  A very long target name that ...        1 B  Low"
        );
    }

    #[test]
    fn marks_a_failed_analysis() {
        let targets = vec![FakeTarget::new("x", None)];
        let state = new_state(&refs(&targets), &[result("x", Status::Failed, None, "Analysis failed: boom")]);
        assert!(!state.items[0].selectable);
        assert_eq!(state.items[0].note, "analysis failed");
        let state = new_state(&refs(&targets), &[]);
        assert_eq!(state.items[0].note, "not analyzed");
    }

    #[test]
    fn maps_keys_to_commands() {
        let c = |ch: char| ch as u16;
        for (key, character, expected) in [
            (VK_UP, 0, Command::Up),
            (VK_DOWN, 0, Command::Down),
            (VK_SPACE, c(' '), Command::Toggle),
            (VK_RETURN, 13, Command::Confirm),
            (VK_ESCAPE, 27, Command::Cancel),
            (0x41, c('a'), Command::SelectAll),
            (0x41, c('A'), Command::SelectAll),
            (0x4E, c('n'), Command::SelectNone),
            (0x51, c('q'), Command::Cancel),
            (0x58, c('x'), Command::Other),
        ] {
            assert_eq!(key_command(key, character), expected, "{key:#x}");
        }
    }

    #[test]
    fn moves_the_cursor_and_wraps_around() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        assert_eq!(apply(&mut state, Command::Up), PickerAction::Continue);
        assert_eq!(state.cursor, 2);
        apply(&mut state, Command::Down);
        assert_eq!(state.cursor, 0);
        apply(&mut state, Command::Down);
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn toggles_the_item_under_the_cursor_but_never_an_unavailable_one() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        apply(&mut state, Command::Toggle);
        assert!(state.items[0].selected);
        apply(&mut state, Command::Toggle);
        assert!(!state.items[0].selected);
        state.cursor = 2;
        apply(&mut state, Command::Toggle);
        assert!(!state.items[2].selected);
    }

    #[test]
    fn selects_all_selectable_items_then_none() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        apply(&mut state, Command::SelectAll);
        let chosen: Vec<bool> = state.items.iter().map(|i| i.selected).collect();
        assert_eq!(chosen, [true, true, false]);
        apply(&mut state, Command::SelectNone);
        assert!(selected(&state).is_empty());
    }

    #[test]
    fn select_all_skips_explicit_only_targets() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        apply(&mut state, Command::SelectAll);
        assert_eq!(selected(&state), ["b-cache", "b-code", "uv", "pip"]);
    }

    #[test]
    fn returns_the_action_for_each_command() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        assert_eq!(apply(&mut state, Command::Confirm), PickerAction::Confirm);
        assert_eq!(apply(&mut state, Command::Cancel), PickerAction::Cancel);
        assert_eq!(apply(&mut state, Command::Other), PickerAction::Continue);
    }

    #[test]
    fn screen_shows_checkboxes_cursor_details_and_selected_total() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        state.items[0].selected = true;
        state.items[1].selected = true;
        let lines = format_screen(&mut state, "Select targets to clean", 100, 0, false);
        assert_eq!(
            texts(&lines),
            [
                "Select targets to clean",
                "Up/Down move   Space select   A all   N none   Enter confirm   Q cancel",
                "",
                "      Target           Size  Risk",
                "> [x] Fake uv        2.0 KB  Low",
                "  [x] Fake pip       1.0 KB  Low",
                "  [-] Fake conda     4.0 KB  Low     clean manually",
                "",
                "  C:\\uv\\cache",
                "  Selected: 2 targets, about 3.0 KB",
            ]
        );
        assert_eq!(lines[4].color, Some(Color::Cyan));
        assert_eq!(lines[5].color, Some(Color::Green));
        assert_eq!(lines[6].color, Some(Color::DarkGray));
    }

    #[test]
    fn every_line_is_one_character_narrower_than_the_window() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        for line in format_screen(&mut state, "t", 40, 0, false) {
            assert_eq!(char_len(&line.text), 39, "{}", line.text);
        }
    }

    #[test]
    fn always_has_the_same_number_of_lines() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let before = format_screen(&mut state, "t", 80, 0, false).len();
        apply(&mut state, Command::Down);
        apply(&mut state, Command::SelectAll);
        assert_eq!(format_screen(&mut state, "t", 80, 0, false).len(), before);
        assert_eq!(before, state.items.len() + 7);
    }

    #[test]
    fn draws_every_row_when_the_window_is_tall_enough() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let lines = format_screen(&mut state, "t", 80, 11, false);
        assert_eq!(lines.len(), 10);
        assert_eq!(drawn_rows(&lines).len(), 3);
        assert_eq!(state.top, 0);
    }

    /// Thirty targets whose sizes fall with the index, so the list keeps
    /// catalog order.
    fn long_targets() -> (Vec<FakeTarget>, Vec<TargetResult>) {
        let ids: Vec<String> = (1..=30).map(|i| format!("t{i:02}")).collect();
        let targets = ids.iter().map(|id| FakeTarget::new(id, None)).collect();
        let analysis = ids
            .iter()
            .enumerate()
            .map(|(i, id)| result(id, Status::AnalysisOnly, Some(1000 * (30 - i as u64)), id))
            .collect();
        (targets, analysis)
    }

    #[test]
    fn fits_a_short_window_and_says_how_many_rows_are_hidden() {
        let (targets, analysis) = long_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        // Twenty lines: at most 19 drawn, 7 of them besides the rows, so 12 rows.
        let lines = format_screen(&mut state, "t", 60, 20, false);
        assert_eq!(lines.len(), 19);
        assert_eq!(drawn_rows(&lines), (0..12).collect::<Vec<_>>());
        assert_eq!(lines[2].text.trim_end(), "");
        assert_eq!(lines[16].text.trim_end(), "  v 18 more below");
    }

    #[test]
    fn scrolls_only_when_the_cursor_leaves_the_drawn_rows() {
        let (targets, analysis) = long_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        for _ in 0..12 {
            apply(&mut state, Command::Down);
        }
        let lines = format_screen(&mut state, "t", 60, 20, false);
        assert_eq!(state.top, 1);
        assert_eq!(drawn_rows(&lines), (1..13).collect::<Vec<_>>());
        assert_eq!(lines[2].text.trim_end(), "  ^ 1 more above");
        assert_eq!(lines[16].text.trim_end(), "  v 17 more below");

        apply(&mut state, Command::Up);
        format_screen(&mut state, "t", 60, 20, false);
        assert_eq!(state.top, 1);
    }

    #[test]
    fn shows_the_end_of_the_list_when_the_cursor_wraps_to_the_last_row() {
        let (targets, analysis) = long_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        apply(&mut state, Command::Up);
        let lines = format_screen(&mut state, "t", 60, 20, false);
        assert_eq!(lines.len(), 19);
        assert_eq!(drawn_rows(&lines), (18..30).collect::<Vec<_>>());
        assert_eq!(lines[16].text.trim_end(), "");
        assert_eq!(lines[2].text.trim_end(), "  ^ 18 more above");

        apply(&mut state, Command::Down);
        format_screen(&mut state, "t", 60, 20, false);
        assert_eq!(state.top, 0);
    }

    #[test]
    fn maps_a_click_on_a_scrolled_list_to_the_row_drawn_there() {
        let (targets, analysis) = long_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        // The wrap to the last row scrolls to rows 18..29; the screen starts at
        // console row 0, so its first target row (t19) is console row 4.
        let mut screen = FakeScreen {
            width: 60,
            height: 20,
            cursor_row: 19,
            mouse: true,
            events: [Event::Command(Command::Up), Event::ClickAt(4), Event::Command(Command::Confirm)].into(),
            ..Default::default()
        };
        assert_eq!(show(&mut state, "t", &mut screen), PickerAction::Confirm);
        assert_eq!(selected(&state), ["t19"]);
        assert!(screen.moves.contains(&0));
    }

    #[test]
    fn show_returns_the_selection_made_with_the_keys() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let mut screen = FakeScreen::with_commands(&[Command::Down, Command::Toggle, Command::Confirm]);
        assert_eq!(show(&mut state, "t", &mut screen), PickerAction::Confirm);
        assert_eq!(selected(&state), ["pip"]);
    }

    #[test]
    fn redraws_in_place_from_where_the_first_drawing_started() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let mut screen = FakeScreen::with_commands(&[Command::Down, Command::Cancel]);
        assert_eq!(show(&mut state, "t", &mut screen), PickerAction::Cancel);
        assert_eq!(screen.moves, [50 - (state.items.len() as i64 + 7)]);
    }

    #[test]
    fn toggles_the_row_under_a_mouse_click() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        // The screen is 10 lines drawn up to row 50, so it starts at row 40;
        // its first target row (uv) is row 44 and pip is row 45.
        let mut screen = FakeScreen {
            mouse: true,
            events: [Event::ClickAt(45), Event::ClickAt(2), Event::Command(Command::Confirm)].into(),
            ..Default::default()
        };
        assert_eq!(show(&mut state, "t", &mut screen), PickerAction::Confirm);
        assert_eq!(selected(&state), ["pip"]);
        assert!(screen.lines.iter().any(|l| l.contains("Space or click select")));
    }

    #[test]
    fn blanks_the_rest_when_the_window_gets_shorter() {
        let (targets, analysis) = long_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let mut screen = FakeScreen::with_commands(&[Command::Down]);
        screen.width = 60;
        screen.height_after_read = Some(20);
        show(&mut state, "t", &mut screen);
        // 37 lines first; then 19 lines and 18 blank ones over the rest.
        assert_eq!(screen.lines.len(), 2 * 37);
        assert!(screen.lines[37 + 19..].iter().all(|l| l == &" ".repeat(59)));
        assert!(!screen.lines[37 + 18].trim().is_empty());
    }

    #[test]
    fn parses_numbered_answers() {
        let select = |indexes: &[usize], all: bool| NumberedAnswer::Select { indexes: indexes.to_vec(), all };
        for (text, expected) in [
            ("1,3", select(&[0, 2], false)),
            (" 3 1 ", select(&[2, 0], false)),
            ("2,2", select(&[1], false)),
            ("a", select(&[0, 1, 2], true)),
            ("ALL", select(&[0, 1, 2], true)),
            ("", NumberedAnswer::Cancel),
            ("0", NumberedAnswer::Invalid),
            ("4", NumberedAnswer::Invalid),
            ("uv", NumberedAnswer::Invalid),
        ] {
            assert_eq!(parse_numbered(Some(text), 3), expected, "{text}");
        }
        assert_eq!(parse_numbered(None, 3), NumberedAnswer::Cancel);
        assert_eq!(parse_numbered(Some("a"), 0), select(&[], true));
    }

    #[test]
    fn numbers_only_selectable_targets_and_asks_again_after_an_invalid_answer() {
        let (targets, analysis) = basic_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let mut host = TestHost::interactive(&["7", "2"]);
        assert_eq!(numbered_selection(&mut state, "t", &mut host), PickerAction::Confirm);
        // Number 2 is pip; scoop was not found and has no row.
        assert_eq!(selected(&state), ["pip"]);
        assert_eq!(host.prompts.len(), 2);
        assert!(host.out.iter().any(|l| l.starts_with("  2) Fake pip ")));
        assert!(host.out.contains(&"Enter numbers from 1 to 2, separated by commas or spaces.".to_string()));
    }

    #[test]
    fn numbered_cancels_on_an_empty_answer_or_the_end_of_input() {
        for answers in [&[""][..], &[]] {
            let (targets, analysis) = basic_targets();
            let mut state = new_state(&refs(&targets), &analysis);
            let mut host = TestHost::interactive(answers);
            assert_eq!(numbered_selection(&mut state, "t", &mut host), PickerAction::Cancel);
            assert!(selected(&state).is_empty());
        }
    }

    #[test]
    fn numbered_all_skips_explicit_only_targets() {
        let (targets, analysis) = grouped_targets();
        let mut state = new_state(&refs(&targets), &analysis);
        let mut host = TestHost::interactive(&["a"]);
        numbered_selection(&mut state, "t", &mut host);
        assert_eq!(selected(&state), ["b-cache", "b-code", "uv", "pip"]);
    }

    #[test]
    fn select_returns_the_targets_picked_in_the_numbered_list() {
        let targets = vec![FakeTarget::new("x", None), FakeTarget::new("y", None)];
        let analysis = vec![result("x", Status::AnalysisOnly, None, ""), result("y", Status::AnalysisOnly, None, "")];
        let mut host = TestHost::interactive(&["a"]);
        let choice = select(&refs(&targets), &analysis, PickerMode::Numbered, false, &mut host);
        assert!(!choice.cancelled);
        let picked: Vec<&str> = choice.targets.iter().map(|t| t.meta().id.as_str()).collect();
        assert_eq!(picked, ["x", "y"]);
    }

    #[test]
    fn select_says_nothing_will_change_in_a_dry_run() {
        let targets = vec![FakeTarget::new("x", None)];
        let mut host = TestHost::interactive(&[""]);
        let choice = select(
            &refs(&targets),
            &[result("x", Status::AnalysisOnly, None, "")],
            PickerMode::Numbered,
            true,
            &mut host,
        );
        assert!(choice.cancelled);
        assert!(host.out[0].contains("dry run; nothing will be changed"));
    }

    #[test]
    fn select_uses_the_host_picker_in_keys_mode() {
        let targets = vec![FakeTarget::new("x", None)];
        let mut host = TestHost::interactive(&[]);
        host.screen = FakeScreen::with_commands(&[Command::Toggle, Command::Confirm]);
        let choice =
            select(&refs(&targets), &[result("x", Status::AnalysisOnly, None, "")], PickerMode::Keys, false, &mut host);
        assert!(!choice.cancelled);
        assert_eq!(choice.targets.len(), 1);
        assert!(host.screen.lines[0].starts_with("Select targets to clean"));
    }

    #[test]
    fn browser_parts_are_grouped_in_the_catalog_but_app_caches_are_not() {
        let catalog = crate::catalog::targets();
        let group = |id: &str| catalog.iter().find(|t| t.meta().id == id).unwrap().meta().group.clone();
        assert_eq!(group("chrome-cache"), "Google Chrome");
        assert_eq!(group("comet-service-workers"), "Comet");
        assert_eq!(group("edge-gpu-cache"), "Microsoft Edge");
        assert_eq!(group("edge-profile"), "Microsoft Edge");
        assert_eq!(group("vscode-cache"), "");
        assert_eq!(group("uv"), "");
    }
}
