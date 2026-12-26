use meridian_toolkit::accelerator;

use crate::{options, portal::Properties};

const MAX_TRIGGER_BYTES: usize = 256;
const MAX_SHORTCUT_ID_BYTES: usize = 256;
const MAX_DESCRIPTION_BYTES: usize = 512;

const MODIFIER_KEYSYMS: &[&str] = &[
    "Shift_L",
    "Shift_R",
    "Control_L",
    "Control_R",
    "Alt_L",
    "Alt_R",
    "Super_L",
    "Super_R",
    "Meta_L",
    "Meta_R",
    "Hyper_L",
    "Hyper_R",
    "Caps_Lock",
    "Shift_Lock",
    "Num_Lock",
    "ISO_Level3_Shift",
    "ISO_Level5_Shift",
    "Mode_switch",
    "VoidSymbol",
];

// Mirrors the session-reserved chords refused unconditionally by the compositor.
pub(super) const SESSION_RESERVED: [&str; 13] = [
    "<Control><Alt>BackSpace",
    "<Control><Alt>F1",
    "<Control><Alt>F2",
    "<Control><Alt>F3",
    "<Control><Alt>F4",
    "<Control><Alt>F5",
    "<Control><Alt>F6",
    "<Control><Alt>F7",
    "<Control><Alt>F8",
    "<Control><Alt>F9",
    "<Control><Alt>F10",
    "<Control><Alt>F11",
    "<Control><Alt>F12",
];

pub(super) struct Asked {
    pub(super) id: String,
    pub(super) description: String,
    pub(super) preferred: Option<String>,
}

pub(super) fn accelerators_match(existing: &str, requested: &str) -> bool {
    // xkbcommon's keysym lookup builds a CString and panics on interior NULs.
    !existing.is_empty()
        && !existing.chars().any(char::is_control)
        && accelerator::same(existing, requested)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub(super) fn asked_of((id, details): (String, Properties)) -> Asked {
    Asked {
        description: truncate_utf8(
            &options::text(&details, "description"),
            MAX_DESCRIPTION_BYTES,
        ),
        preferred: accelerator_of(&options::text(&details, "preferred_trigger")),
        id: truncate_utf8(&id, MAX_SHORTCUT_ID_BYTES),
    }
}

pub(super) fn accelerator_of(trigger: &str) -> Option<String> {
    // Reject control characters before trimming or calling xkbcommon, whose
    // keysym lookup builds a CString and panics on interior NULs.
    if trigger.len() > MAX_TRIGGER_BYTES || trigger.chars().any(char::is_control) {
        return None;
    }
    let trigger = trigger.trim();
    if trigger.is_empty() {
        return None;
    }
    let text = if trigger.starts_with('<') {
        if !angle_trigger_valid(trigger) {
            return None;
        }
        trigger.to_owned()
    } else {
        plus_trigger_to_accelerator(trigger)?
    };
    let canonical = accelerator::canonical(&text)?;
    let parsed = meridian_desktop::accelerator::parse(&canonical)?;
    if MODIFIER_KEYSYMS.contains(&parsed.key) {
        return None;
    }
    Some(canonical)
}

fn angle_trigger_valid(trigger: &str) -> bool {
    if trigger.contains('+') || trigger.chars().any(char::is_whitespace) {
        return false;
    }
    let mut seen = [false; 4];
    let mut rest = trigger;
    while let Some(tail) = rest.strip_prefix('<') {
        let Some((name, after)) = tail.split_once('>') else {
            return false;
        };
        let slot = match name.to_ascii_lowercase().as_str() {
            "shift" => 0,
            "control" | "ctrl" | "primary" => 1,
            "alt" | "mod1" => 2,
            "super" | "mod4" => 3,
            _ => return false,
        };
        if seen[slot] {
            return false;
        }
        seen[slot] = true;
        rest = after;
    }
    !rest.is_empty() && !rest.contains('<') && !rest.contains('>')
}

fn plus_trigger_to_accelerator(trigger: &str) -> Option<String> {
    let mut parts: Vec<&str> = trigger.split('+').map(str::trim).collect();
    let key = parts.pop().filter(|key| {
        !key.is_empty()
            && !key.contains('<')
            && !key.contains('>')
            && !key.chars().any(char::is_whitespace)
    })?;
    let mut seen = [false; 4];
    let mut text = String::new();
    for modifier in parts {
        let (slot, tag) = match modifier.to_ascii_uppercase().as_str() {
            "SHIFT" => (Some(0), "<Shift>"),
            "CTRL" | "CONTROL" => (Some(1), "<Control>"),
            "ALT" => (Some(2), "<Alt>"),
            "LOGO" | "SUPER" => (Some(3), "<Super>"),
            "NUM" => (None, ""),
            _ => return None,
        };
        if let Some(index) = slot {
            if seen[index] {
                return None;
            }
            seen[index] = true;
        }
        text.push_str(tag);
    }
    text.push_str(key);
    Some(text)
}
