//! Keyboard shortcut strings such as `<Control><Alt>m`: parsing,
//! canonicalization, comparison, and user-facing key labels.
//!
//! ```
//! use meridian_toolkit::accelerator;
//!
//! assert_eq!(accelerator::label("<Control><Alt>m"), "Ctrl+Alt+M");
//! assert!(accelerator::same("<Primary>q", "<Control>Q"));
//! ```

use xkbcommon::xkb::{self, Keysym};

use crate::view::{Keystroke, Modifiers};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Held {
    shift: bool,
    control: bool,
    alt: bool,
    super_key: bool,
}

fn parse(text: &str) -> Option<(Held, Keysym)> {
    let parsed = meridian_desktop::accelerator::parse(text)?;
    let held = Held {
        shift: parsed.shift,
        control: parsed.control,
        alt: parsed.alt,
        super_key: parsed.super_key,
    };
    let keysym = xkb::keysym_from_name(parsed.key, xkb::KEYSYM_CASE_INSENSITIVE);
    (keysym != Keysym::NoSymbol).then(|| (held, lower(keysym)))
}

fn lower(keysym: Keysym) -> Keysym {
    match keysym.key_char() {
        Some(character) if character.is_uppercase() => character
            .to_lowercase()
            .next()
            .map_or(keysym, |lower| xkb::utf32_to_keysym(u32::from(lower))),
        _ => keysym,
    }
}

/// `text` written the one way accelerators are kept.
pub fn canonical(text: &str) -> Option<String> {
    let (held, keysym) = parse(text)?;
    let mut written = String::new();
    for (on, name) in [
        (held.shift, "<Shift>"),
        (held.control, "<Control>"),
        (held.alt, "<Alt>"),
        (held.super_key, "<Super>"),
    ] {
        if on {
            written.push_str(name);
        }
    }
    written.push_str(&xkb::keysym_get_name(keysym));
    Some(written)
}

/// How `text` is shown to a person, such as Ctrl+Alt+M; empty for one
/// that cannot be read.
pub fn label(text: &str) -> String {
    parts(text).join("+")
}

/// The keys of `text` as they are shown, modifiers first: Ctrl, Alt, M;
/// none for one that cannot be read.
pub fn parts(text: &str) -> Vec<String> {
    let Some((held, keysym)) = parse(text) else {
        return Vec::new();
    };
    let mut parts: Vec<String> = [
        (held.control, "Ctrl"),
        (held.shift, "Shift"),
        (held.alt, "Alt"),
        (held.super_key, "Super"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| name.to_owned())
    .collect();
    let key = match keysym.key_char() {
        // libxkbcommon names these by their older names, Prior and Next.
        _ if keysym == Keysym::Page_Up => "Page Up".to_owned(),
        _ if keysym == Keysym::Page_Down => "Page Down".to_owned(),
        _ if keysym == Keysym::BackSpace => "Backspace".to_owned(),
        _ if keysym == Keysym::Left => "←".to_owned(),
        _ if keysym == Keysym::Up => "↑".to_owned(),
        _ if keysym == Keysym::Right => "→".to_owned(),
        _ if keysym == Keysym::Down => "↓".to_owned(),
        Some(' ') => "Space".to_owned(),
        Some(character) if keysym.is_keypad_key() && !character.is_control() => {
            format!("KP {character}")
        }
        Some(character) if !character.is_control() => character.to_uppercase().collect(),
        _ => spoken_name(&xkb::keysym_get_name(keysym)),
    };
    parts.push(key);
    parts
}

fn spoken_name(name: &str) -> String {
    let Some(function_key) = name.strip_prefix("XF86") else {
        return name.replace('_', " ");
    };
    let named = match function_key {
        "AudioRaiseVolume" => "Volume Up",
        "AudioLowerVolume" => "Volume Down",
        "AudioMute" => "Mute",
        "AudioMicMute" => "Mic Mute",
        "AudioPlay" => "Play",
        "AudioPause" => "Pause",
        "AudioNext" => "Next Track",
        "AudioPrev" => "Previous Track",
        "MonBrightnessUp" => "Brightness Up",
        "MonBrightnessDown" => "Brightness Down",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_owned();
    }
    let mut words = String::new();
    let mut after_lower = false;
    for character in function_key.chars() {
        if character == '_' {
            words.push(' ');
        } else {
            if after_lower && character.is_uppercase() {
                words.push(' ');
            }
            words.push(character);
        }
        after_lower = character.is_lowercase();
    }
    words
}

/// Whether `a` and `b` are the same shortcut, however each is written:
/// `<Super>H` and `<Super>h`, `<Primary>q` and `<Control>q`.
pub fn same(a: &str, b: &str) -> bool {
    parse(a).is_some_and(|a| parse(b) == Some(a))
}

/// The modifiers `text` holds; none for one that cannot be read.
pub fn modifiers(text: &str) -> Option<Modifiers> {
    parse(text).map(|(held, _)| Modifiers {
        shift: held.shift,
        control: held.control,
        alt: held.alt,
        logo: held.super_key,
        ..Modifiers::default()
    })
}

fn on_keypad(text: &str) -> bool {
    parse(text).is_some_and(|(_, keysym)| keysym.is_keypad_key())
}

/// The keys of the first two of `accelerators`, as `parts` shows them, for
/// a place with room for little. Keypad shortcuts are left out beside others,
/// being mostly copies of them, but shown when they are all there is.
pub fn listed(accelerators: &[String]) -> Vec<Vec<String>> {
    let elsewhere = accelerators.iter().any(|text| !on_keypad(text));
    accelerators
        .iter()
        .filter(|text| !(elsewhere && on_keypad(text)))
        .map(|text| parts(text))
        .filter(|parts| !parts.is_empty())
        .take(2)
        .collect()
}

pub(crate) fn is_latin(keysym: Keysym) -> bool {
    let raw = keysym.raw();
    (0x0020..=0x007e).contains(&raw) || (0x00a0..=0x00ff).contains(&raw)
}

pub(crate) fn latin_fallback(keystroke: &Keystroke) -> Option<Keysym> {
    let held = keystroke.modifiers;
    if !(held.control || held.alt || held.logo) || is_latin(keystroke.plain) {
        return None;
    }
    keystroke
        .latin_keysym
        .filter(|&sym| is_latin(sym) && !sym.is_modifier_key())
}

fn format_accelerator(held: Modifiers, keysym: Keysym) -> String {
    let mut written = String::new();
    for (on, name) in [
        (held.shift, "<Shift>"),
        (held.control, "<Control>"),
        (held.alt, "<Alt>"),
        (held.logo, "<Super>"),
    ] {
        if on {
            written.push_str(name);
        }
    }
    written.push_str(&xkb::keysym_get_name(lower(keysym)));
    written
}

/// The accelerator `keystroke` makes, written the one way they are kept:
/// its modifiers and its key as it is with none held, so Shift+Super+Q is
/// `<Shift><Super>q`; none for a modifier pressed alone.
pub fn of(keystroke: &Keystroke) -> Option<String> {
    if keystroke.keysym.is_modifier_key() || keystroke.plain.is_modifier_key() {
        return None;
    }
    let sym = latin_fallback(keystroke).unwrap_or(keystroke.plain);
    Some(format_accelerator(keystroke.modifiers, sym))
}

/// Whether `keystroke` strikes `accelerator`: by its key as it is with no
/// modifier held, Shift written out, or by the symbol Shift made of it, so
/// that `<Control>question` is struck where Shift and the key give `?`.
pub(crate) fn struck(keystroke: &Keystroke, accelerator: &str) -> bool {
    if keystroke.keysym.is_modifier_key() || keystroke.plain.is_modifier_key() {
        return false;
    }
    [
        Some(format_accelerator(keystroke.modifiers, keystroke.plain)),
        latin_fallback(keystroke).map(|sym| format_accelerator(keystroke.modifiers, sym)),
        shifted(keystroke),
    ]
    .into_iter()
    .flatten()
    .any(|struck| same(&struck, accelerator))
}

fn shifted(keystroke: &Keystroke) -> Option<String> {
    if !keystroke.modifiers.shift || lower(keystroke.keysym) == lower(keystroke.plain) {
        return None;
    }
    Some(format_accelerator(
        Modifiers {
            shift: false,
            ..keystroke.modifiers
        },
        keystroke.keysym,
    ))
}

#[cfg(test)]
mod tests;
