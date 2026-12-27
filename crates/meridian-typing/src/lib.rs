//! Typing through a virtual keyboard as a keyboard with a key for every
//! character would type, whatever layouts the session has: the keymap it is
//! given has the modifiers, the keys with no text and a key for each
//! character typed lately, and is given again only for a character it
//! lacks.

use std::{
    fmt::Write as _,
    io::Write,
    ops::BitOr,
    os::fd::AsFd,
    time::{SystemTime, UNIX_EPOCH},
};

use wayland_client::protocol::wl_keyboard;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;

const MODIFIERS: [(&str, &str); 4] = [
    ("Shift_L", "Shift"),
    ("Control_L", "Control"),
    ("Alt_L", "Mod1"),
    ("Super_L", "Mod4"),
];
const FIRST_MODIFIER: u32 = 9;
const FIRST_NAMED: u32 = FIRST_MODIFIER + MODIFIERS.len() as u32;
const FIRST_CHARACTER: u32 = FIRST_NAMED + Named::ALL.len() as u32;
const MAX_CHARACTERS: usize = 200;
const NAME: &str = "meridian-typing";

/// Whether the keymap text is a dedicated typing map (false for the
/// session's map).
pub fn typing_keymap(keymap: &str) -> bool {
    keymap.contains(&format!("xkb_keycodes \"{NAME}\""))
}

/// A stretch of text and what types it: the keymap to hand the client, if
/// it needs another than the last, and the protocol's codes of the keys to tap
/// in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub keymap: Option<String>,
    pub codes: Vec<u32>,
}

/// The keys of text a compositor types itself, having no virtual keyboard to
/// hand keymaps to. A character keeps its key from one text to the next, as an
/// X11 client asks for the keymap only as it reads a key, and has to find that
/// key in whichever keymap is the newest by then.
#[derive(Debug, Default)]
pub struct TextKeys {
    characters: Vec<char>,
    given: bool,
}

impl TextKeys {
    /// What types `text`, in as many keymaps as its characters take.
    pub fn stretches(&mut self, text: &str) -> Vec<Stretch> {
        let mut stretches = Vec::new();
        let Ok(()) = self.step_text::<std::convert::Infallible>(text, |keymap, codes| {
            stretches.push(Stretch {
                keymap,
                codes: codes.to_vec(),
            });
            Ok(())
        });
        stretches
    }

    fn step_text<E>(
        &mut self,
        text: &str,
        mut emit: impl FnMut(Option<String>, &[u32]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut codes = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(character) = chars.next() {
            if character == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if let Some(named) = named_for(character) {
                codes.push(named.code() - 8);
                continue;
            }
            let at = self.characters.iter().position(|&had| had == character);
            if at.is_none() && self.characters.len() == MAX_CHARACTERS {
                if !codes.is_empty() {
                    let map = (!self.given).then(|| keymap(&self.characters));
                    emit(map, &codes)?;
                    self.given = true;
                    codes.clear();
                }
                self.given = false;
                self.characters.clear();
            }
            let index = at.unwrap_or_else(|| {
                self.given = false;
                self.characters.push(character);
                self.characters.len() - 1
            });
            codes.push(FIRST_CHARACTER + index as u32 - 8);
        }
        let map = (!self.given).then(|| keymap(&self.characters));
        emit(map, &codes)?;
        self.given = true;
        Ok(())
    }

    fn step_press<E>(
        &mut self,
        key: Key,
        emit: impl FnOnce(Option<String>, u32) -> Result<(), E>,
    ) -> Result<(), E> {
        let code = match key {
            Key::Named(named) => named.code(),
            Key::Character(character) => {
                if let Some(named) = named_for(character) {
                    named.code()
                } else {
                    self.ensure_character(character)
                }
            }
        };
        let map = (!self.given).then(|| keymap(&self.characters));
        emit(map, code - 8)?;
        self.given = true;
        Ok(())
    }

    fn ensure_character(&mut self, character: char) -> u32 {
        if let Some(index) = self.characters.iter().position(|&had| had == character) {
            return FIRST_CHARACTER + index as u32;
        }
        if self.characters.len() == MAX_CHARACTERS {
            self.given = false;
            self.characters.clear();
        }
        self.given = false;
        self.characters.push(character);
        FIRST_CHARACTER + (self.characters.len() - 1) as u32
    }
}

fn named_for(character: char) -> Option<Named> {
    match character {
        '\n' | '\r' => Some(Named::Return),
        '\t' => Some(Named::Tab),
        '\x08' => Some(Named::BackSpace),
        '\x1b' => Some(Named::Escape),
        _ => None,
    }
}

/// A key with no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Escape,
    Tab,
    BackSpace,
    Return,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

impl Named {
    /// F1 to F12, in order.
    pub const FUNCTIONS: [Self; 12] = [
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
    ];
    const ALL: [Self; 25] = [
        Self::Escape,
        Self::Tab,
        Self::BackSpace,
        Self::Return,
        Self::Left,
        Self::Right,
        Self::Up,
        Self::Down,
        Self::Home,
        Self::End,
        Self::PageUp,
        Self::PageDown,
        Self::Delete,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
    ];

    fn keysym(self) -> &'static str {
        match self {
            Self::Escape => "Escape",
            Self::Tab => "Tab",
            Self::BackSpace => "BackSpace",
            Self::Return => "Return",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "Prior",
            Self::PageDown => "Next",
            Self::Delete => "Delete",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
        }
    }

    fn code(self) -> u32 {
        let index = Self::ALL
            .iter()
            .position(|&named| named == self)
            .unwrap_or(0);
        FIRST_NAMED + index as u32
    }
}

/// Modifiers held for a key, by their bits in the keymap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u32);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1);
    pub const CONTROL: Self = Self(1 << 2);
    pub const ALT: Self = Self(1 << 3);
    pub const SUPER: Self = Self(1 << 6);
}

impl BitOr for Modifiers {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// What is pressed: a key with no text, or a character's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Named(Named),
    Character(char),
}

pub struct Typist {
    keyboard: ZwpVirtualKeyboardV1,
    keys: TextKeys,
}

impl Typist {
    pub fn new(keyboard: ZwpVirtualKeyboardV1) -> Self {
        Self {
            keyboard,
            keys: TextKeys::default(),
        }
    }

    /// Types `text` into what has the keyboard.
    ///
    /// # Errors
    /// When the keymap with its characters cannot be written.
    pub fn type_text(&mut self, text: &str) -> std::io::Result<()> {
        let keyboard = &self.keyboard;
        self.keys.step_text(text, |map, codes| {
            if let Some(map) = map {
                give_keymap(keyboard, &map)?;
            }
            for &code in codes {
                tap(keyboard, code, Modifiers::NONE);
            }
            Ok(())
        })
    }

    /// Presses `key` and lets go of it, `modifiers` held meanwhile.
    ///
    /// # Errors
    /// When a keymap with its key cannot be written.
    pub fn press(&mut self, key: Key, modifiers: Modifiers) -> std::io::Result<()> {
        let keyboard = &self.keyboard;
        self.keys.step_press(key, |map, code| {
            if let Some(map) = map {
                give_keymap(keyboard, &map)?;
            }
            tap(keyboard, code, modifiers);
            Ok(())
        })
    }
}

fn give_keymap(keyboard: &ZwpVirtualKeyboardV1, keymap: &str) -> std::io::Result<()> {
    let file = rustix::fs::memfd_create("keymap", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(file);
    file.write_all(keymap.as_bytes())?;
    keyboard.keymap(
        wl_keyboard::KeymapFormat::XkbV1.into(),
        file.as_fd(),
        u32::try_from(keymap.len()).unwrap_or(u32::MAX),
    );
    Ok(())
}

fn tap(keyboard: &ZwpVirtualKeyboardV1, keycode: u32, modifiers: Modifiers) {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u32);
    if modifiers != Modifiers::NONE {
        keyboard.modifiers(modifiers.0, 0, 0, 0);
    }
    keyboard.key(time, keycode, wl_keyboard::KeyState::Pressed.into());
    keyboard.key(time, keycode, wl_keyboard::KeyState::Released.into());
    if modifiers != Modifiers::NONE {
        keyboard.modifiers(0, 0, 0, 0);
    }
}

fn keymap(characters: &[char]) -> String {
    let (mut codes, mut symbols) = (String::new(), String::new());
    let mut key = |code: u32, keysym: &str| {
        let _ = write!(codes, "<K{code}> = {code};");
        let _ = write!(symbols, "key <K{code}> {{ [ {keysym} ] }};");
    };
    for (code, (keysym, _)) in (FIRST_MODIFIER..).zip(MODIFIERS) {
        key(code, keysym);
    }
    for named in Named::ALL {
        key(named.code(), named.keysym());
    }
    for (code, &character) in (FIRST_CHARACTER..).zip(characters) {
        key(code, &format!("U{:04X}", u32::from(character)));
    }
    // Xwayland drops a keymap that binds no modifier, keeping its own.
    for (code, (_, modifier)) in (FIRST_MODIFIER..).zip(MODIFIERS) {
        let _ = write!(symbols, "modifier_map {modifier} {{ <K{code}> }};");
    }
    let last = FIRST_CHARACTER + u32::try_from(characters.len()).unwrap_or(0);
    format!(
        "xkb_keymap {{\n\
         xkb_keycodes \"{NAME}\" {{ minimum = 8; maximum = {last}; {codes} }};\n\
         xkb_types {{ include \"complete\" }};\n\
         xkb_compatibility {{ include \"complete\" }};\n\
         xkb_symbols {{ {symbols} }};\n\
         }};\n\0"
    )
}

#[cfg(test)]
mod tests;
