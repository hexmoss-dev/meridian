//! Keyboard editing, pointer selection, wheel scrolling, clipboard, and IME
//! handling for [`CodeEditor`](super::CodeEditor).

use super::{
    buffer::{CodeBuffer, CodePos},
    layout::{RevealCaret, ViewportMetrics},
};
use crate::{
    entry::{Composed, Preedit, Secret},
    view::{Keystroke, Keysym, Modifiers},
};

/// Maximum surrounding text bytes reported to an input method (matches the
/// Wayland text-input-v3 limit).
const SURROUNDING_LIMIT: usize = 4000;

/// Lines scrolled per discrete mouse-wheel notch.
const LINES_PER_NOTCH: f32 = 3.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CodeAction {
    Passed,
    Handled,
    Paste,
    Copy(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WrappedMove {
    Up { shift: bool },
    Down { shift: bool },
    Home { shift: bool },
    End { shift: bool },
}

pub(crate) fn wrapped_nav_for_key(keystroke: &Keystroke) -> Option<WrappedMove> {
    if !keystroke.pressed {
        return None;
    }
    let held = keystroke.modifiers;
    if held.control || held.alt || held.logo {
        return None;
    }
    let shift = held.shift;
    match keystroke.keysym {
        Keysym::Up | Keysym::KP_Up => Some(WrappedMove::Up { shift }),
        Keysym::Down | Keysym::KP_Down => Some(WrappedMove::Down { shift }),
        Keysym::Home | Keysym::KP_Home => Some(WrappedMove::Home { shift }),
        Keysym::End | Keysym::KP_End => Some(WrappedMove::End { shift }),
        _ => None,
    }
}

pub(crate) fn handle_key(
    buffer: &mut CodeBuffer,
    keystroke: &Keystroke,
    read_only: bool,
    page_lines: usize,
) -> (CodeAction, RevealCaret) {
    if !keystroke.pressed {
        return (CodeAction::Passed, RevealCaret::None);
    }
    let held = keystroke.modifiers;
    if !keystroke.text.is_empty() && !held.control && !held.alt && !held.logo {
        if read_only {
            return (CodeAction::Passed, RevealCaret::None);
        }
        buffer.insert(&keystroke.text);
        return (CodeAction::Handled, RevealCaret::EnsureVisible);
    }
    if held.control && !held.alt && !held.logo {
        let sym = crate::accelerator::latin_fallback(keystroke).unwrap_or(keystroke.plain);
        if let Some(outcome) = handle_ctrl_shortcut(buffer, sym, held.shift, read_only) {
            return outcome;
        }
    }
    handle_special_key(buffer, keystroke, read_only, page_lines.max(1))
}

fn handle_ctrl_shortcut(
    buffer: &mut CodeBuffer,
    sym: Keysym,
    shift: bool,
    read_only: bool,
) -> Option<(CodeAction, RevealCaret)> {
    match (sym, shift) {
        (Keysym::z | Keysym::Z, false) if !read_only => {
            let _ = buffer.undo();
            Some((CodeAction::Handled, RevealCaret::EnsureVisible))
        }
        (Keysym::z | Keysym::Z, true) | (Keysym::y | Keysym::Y, false) if !read_only => {
            let _ = buffer.redo();
            Some((CodeAction::Handled, RevealCaret::EnsureVisible))
        }
        (Keysym::a | Keysym::A, false) => {
            buffer.select_all();
            Some((CodeAction::Handled, RevealCaret::None))
        }
        (Keysym::c | Keysym::C | Keysym::Insert | Keysym::KP_Insert, false) => {
            let action = buffer
                .selected_text()
                .map_or(CodeAction::Handled, CodeAction::Copy);
            Some((action, RevealCaret::None))
        }
        (Keysym::x | Keysym::X, false) if !read_only => {
            let action = buffer
                .cut_selection()
                .map_or(CodeAction::Handled, CodeAction::Copy);
            Some((action, RevealCaret::EnsureVisible))
        }
        (Keysym::v | Keysym::V, false) if !read_only => {
            Some((CodeAction::Paste, RevealCaret::EnsureVisible))
        }
        _ => None,
    }
}

fn handle_special_key(
    buffer: &mut CodeBuffer,
    keystroke: &Keystroke,
    read_only: bool,
    page_lines: usize,
) -> (CodeAction, RevealCaret) {
    let held = keystroke.modifiers;
    if held.alt || held.logo {
        return (CodeAction::Passed, RevealCaret::None);
    }
    match keystroke.keysym {
        Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter if !read_only && !held.control => {
            buffer.insert_newline();
            (CodeAction::Handled, RevealCaret::EnsureVisible)
        }
        Keysym::Tab | Keysym::ISO_Left_Tab if !read_only && !held.control => {
            if held.shift || keystroke.keysym == Keysym::ISO_Left_Tab {
                buffer.dedent();
            } else {
                buffer.indent();
            }
            (CodeAction::Handled, RevealCaret::EnsureVisible)
        }
        Keysym::BackSpace if !read_only => {
            if held.control {
                buffer.delete_word_backward();
            } else {
                buffer.delete_backward();
            }
            (CodeAction::Handled, RevealCaret::EnsureVisible)
        }
        Keysym::Delete | Keysym::KP_Delete if held.shift && !held.control && !read_only => {
            let action = buffer
                .cut_selection()
                .map_or(CodeAction::Handled, CodeAction::Copy);
            (action, RevealCaret::EnsureVisible)
        }
        Keysym::Delete | Keysym::KP_Delete if !read_only => {
            if held.control {
                buffer.delete_word_forward();
            } else {
                buffer.delete_forward();
            }
            (CodeAction::Handled, RevealCaret::EnsureVisible)
        }
        Keysym::Insert | Keysym::KP_Insert if held.shift && !held.control && !read_only => {
            (CodeAction::Paste, RevealCaret::EnsureVisible)
        }
        _ => handle_navigation_key(buffer, keystroke.keysym, held, page_lines),
    }
}

fn handle_navigation_key(
    buffer: &mut CodeBuffer,
    keysym: Keysym,
    held: Modifiers,
    page_lines: usize,
) -> (CodeAction, RevealCaret) {
    let shift = held.shift;
    match keysym {
        Keysym::Left | Keysym::KP_Left => {
            if held.control {
                buffer.move_word_left(shift);
            } else {
                buffer.move_left(shift);
            }
        }
        Keysym::Right | Keysym::KP_Right => {
            if held.control {
                buffer.move_word_right(shift);
            } else {
                buffer.move_right(shift);
            }
        }
        Keysym::Up | Keysym::KP_Up if !held.control => buffer.move_up(shift),
        Keysym::Down | Keysym::KP_Down if !held.control => buffer.move_down(shift),
        Keysym::Home | Keysym::KP_Home => {
            if held.control {
                buffer.move_doc_start(shift);
            } else {
                buffer.move_line_start(shift);
            }
        }
        Keysym::End | Keysym::KP_End => {
            if held.control {
                buffer.move_doc_end(shift);
            } else {
                buffer.move_line_end(shift);
            }
        }
        Keysym::Page_Up | Keysym::KP_Page_Up if !held.control => {
            let delta = isize::try_from(page_lines).unwrap_or(isize::MAX);
            buffer.move_page(-delta, shift);
        }
        Keysym::Page_Down | Keysym::KP_Page_Down if !held.control => {
            let delta = isize::try_from(page_lines).unwrap_or(isize::MAX);
            buffer.move_page(delta, shift);
        }
        _ => return (CodeAction::Passed, RevealCaret::None),
    }
    (CodeAction::Handled, RevealCaret::EnsureVisible)
}

pub(crate) fn apply_paste(buffer: &mut CodeBuffer, pasted: &Secret, read_only: bool) -> bool {
    if read_only {
        return false;
    }
    let clean: String = pasted
        .as_str()
        .chars()
        .filter(|&ch| ch == '\n' || ch == '\r' || ch == '\t' || !ch.is_control())
        .collect();
    if clean.is_empty() && buffer.selection().is_none() {
        return false;
    }
    buffer.insert(&clean);
    true
}

pub(crate) fn apply_compose(
    buffer: &mut CodeBuffer,
    preedit_slot: &mut Option<Preedit>,
    composed: Composed,
    read_only: bool,
) -> bool {
    if read_only {
        *preedit_slot = None;
        return false;
    }
    let mut changed = false;
    let (before_bytes, after_bytes) = composed.delete;
    if before_bytes > 0 || after_bytes > 0 {
        let caret = buffer.cursor();
        let line_len = buffer.line(caret.line).map_or(0, str::len);
        let start_col = caret.col.saturating_sub(before_bytes);
        let end_col = caret.col.saturating_add(after_bytes).min(line_len);
        let start = buffer.clamp_pos(CodePos::new(caret.line, start_col));
        let end = buffer.clamp_pos(CodePos::new(caret.line, end_col));
        if start < end {
            buffer.replace_range(start, end, "");
            changed = true;
        }
    }
    if let Some(commit) = composed.commit {
        let text = commit.as_str();
        if !text.is_empty() || buffer.selection().is_some() {
            buffer.insert(text);
            changed = true;
        }
    }
    *preedit_slot = composed
        .preedit
        .filter(|composition| !composition.text.as_str().is_empty());
    changed
}

pub(crate) fn surrounding_for_ime(buffer: &CodeBuffer) -> Option<(String, usize, usize)> {
    let caret = buffer.cursor();
    let line = buffer.line(caret.line)?;
    let (window_start, window_end) = if line.len() <= SURROUNDING_LIMIT {
        (0, line.len())
    } else {
        let half = SURROUNDING_LIMIT / 2;
        let start = line.ceil_char_boundary(caret.col.saturating_sub(half));
        let end = line.floor_char_boundary((start + SURROUNDING_LIMIT).min(line.len()));
        (start, end)
    };
    let anchor = buffer.anchor();
    let anchor_col = match anchor.line.cmp(&caret.line) {
        std::cmp::Ordering::Less => window_start,
        std::cmp::Ordering::Greater => window_end,
        std::cmp::Ordering::Equal => anchor.col.clamp(window_start, window_end),
    };
    let local_caret = caret.col.clamp(window_start, window_end) - window_start;
    let local_anchor = anchor_col - window_start;
    Some((
        line[window_start..window_end].to_owned(),
        local_caret,
        local_anchor,
    ))
}

pub(crate) fn apply_wheel_delta(
    scroll: (f32, f32),
    delta: (f32, f32),
    notches: bool,
    keys: Modifiers,
    word_wrap: bool,
    metrics: ViewportMetrics,
) -> (f32, f32) {
    let scale = if notches {
        metrics.line_height * LINES_PER_NOTCH
    } else {
        1.0
    };
    let (mut dx, mut dy) = (delta.0 * scale, delta.1 * scale);
    if keys.shift && dx == 0.0 && !word_wrap {
        dx = dy;
        dy = 0.0;
    }
    let next_x = if word_wrap {
        0.0
    } else {
        (scroll.0 + dx).clamp(0.0, metrics.max_scroll_x)
    };
    let next_y = (scroll.1 + dy).clamp(0.0, metrics.max_scroll_y);
    (next_x, next_y)
}
