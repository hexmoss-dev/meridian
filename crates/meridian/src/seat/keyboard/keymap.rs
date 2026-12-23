use std::{
    ffi::CString,
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::atomic::{AtomicU64, Ordering},
};

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use wayland_server::{
    Resource,
    protocol::wl_keyboard::{KeymapFormat, WlKeyboard},
};
use xkbcommon::xkb::{self, Keysym};

use super::KeyboardData;
use crate::serial::Serial;

static KEYMAPS: AtomicU64 = AtomicU64::new(1);

/// The keymap compiled to text in a sealed file, one for every client: a
/// client maps it but cannot change it under the others.
#[derive(Debug)]
pub struct KeymapFile {
    file: OwnedFd,
    size: u32,
    id: u64,
}

impl KeymapFile {
    pub fn new(keymap: &xkb::Keymap) -> io::Result<Self> {
        let text = CString::new(keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let bytes = text.as_bytes_with_nul();
        let file = memfd_create(
            c"meridian-keymap",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?;
        let mut written = 0;
        while written < bytes.len() {
            written += rustix::io::write(&file, &bytes[written..])?;
        }
        fcntl_add_seals(
            &file,
            SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL,
        )?;
        let size = u32::try_from(bytes.len())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok(Self {
            file,
            size,
            id: KEYMAPS.fetch_add(1, Ordering::Relaxed),
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub(super) fn send(&self, keyboard: &WlKeyboard) {
        keyboard.keymap(KeymapFormat::XkbV1, self.fd(), self.size);
        if let Some(data) = keyboard.data::<KeyboardData>() {
            data.keymap.store(self.id, Ordering::Relaxed);
        }
    }

    pub(super) fn ready(&self, keyboard: &WlKeyboard) {
        let has = keyboard
            .data::<KeyboardData>()
            .is_some_and(|data| data.keymap.load(Ordering::Relaxed) == self.id);
        if !has {
            self.send(keyboard);
        }
    }
}

/// The modifiers in effect, and serialized as clients are told them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModifiersState {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub caps_lock: bool,
    pub logo: bool,
    pub num_lock: bool,
    pub serialized: SerializedModifiers,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SerializedModifiers {
    pub depressed: u32,
    pub latched: u32,
    pub locked: u32,
    pub layout: u32,
}

impl SerializedModifiers {
    pub(super) fn of(state: &xkb::State) -> Self {
        Self {
            depressed: state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            latched: state.serialize_mods(xkb::STATE_MODS_LATCHED),
            locked: state.serialize_mods(xkb::STATE_MODS_LOCKED),
            layout: state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        }
    }

    pub(super) fn send(self, keyboard: &WlKeyboard, serial: Serial) {
        keyboard.modifiers(
            serial.into(),
            self.depressed,
            self.latched,
            self.locked,
            self.layout,
        );
    }
}

impl ModifiersState {
    pub(super) fn of(state: &xkb::State) -> Self {
        let active = |name| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        Self {
            ctrl: active(xkb::MOD_NAME_CTRL),
            alt: active(xkb::MOD_NAME_ALT),
            shift: active(xkb::MOD_NAME_SHIFT),
            caps_lock: active(xkb::MOD_NAME_CAPS),
            logo: active(xkb::MOD_NAME_LOGO),
            num_lock: active(xkb::MOD_NAME_NUM),
            serialized: SerializedModifiers::of(state),
        }
    }
}

/// The keyboards' lights.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LedState {
    pub num: bool,
    pub caps: bool,
    pub scroll: bool,
}

impl LedState {
    pub(super) fn of(state: &xkb::State) -> Self {
        Self {
            num: state.led_name_is_active(xkb::LED_NAME_NUM),
            caps: state.led_name_is_active(xkb::LED_NAME_CAPS),
            scroll: state.led_name_is_active(xkb::LED_NAME_SCROLL),
        }
    }
}

/// The layouts, variants and options a keymap is made from.
#[derive(Debug, Clone, Copy, Default)]
pub struct XkbConfig<'a> {
    pub layout: &'a str,
    pub variant: &'a str,
    pub options: Option<&'a str>,
}

impl XkbConfig<'_> {
    pub(super) fn compile(&self, context: &xkb::Context) -> io::Result<xkb::Keymap> {
        xkb::Keymap::new_from_names(
            context,
            "",
            "",
            self.layout,
            self.variant,
            self.options.map(str::to_owned),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "xkbcommon compiled no keymap"))
    }
}

/// The symbols a key gives, read as it went down or up.
#[derive(Debug, Clone)]
pub struct KeySyms {
    /// With the modifiers and layout in effect.
    pub modified: Vec<Keysym>,
    /// On the first level of the layout in effect, as if no modifier were
    /// held.
    pub raw: Vec<Keysym>,
    /// The first raw one when it is Latin or no character, else the first
    /// Latin letter of another layout: what a shortcut naming a letter is
    /// matched against on a layout without Latin letters.
    pub latin: Option<Keysym>,
    /// The level-1 ASCII digit on layouts where top-row digits require Shift
    /// (such as AZERTY or Czech), used as a fallback for digit shortcuts.
    pub shifted_digit: Option<Keysym>,
}

impl KeySyms {
    /// The one symbol the key gives, as when it types.
    pub fn modified_sym(&self) -> Keysym {
        self.modified.first().copied().unwrap_or(Keysym::NoSymbol)
    }
}

/// What a key or a change to the state changed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Changed {
    pub modifiers: bool,
    pub leds: bool,
}
