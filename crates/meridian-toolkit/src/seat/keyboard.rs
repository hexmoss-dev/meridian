use std::{
    os::{fd::OwnedFd, unix::fs::FileExt},
    time::Duration,
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    backend::ObjectId,
    protocol::{
        wl_keyboard::{self, KeyState, WlKeyboard},
        wl_surface::WlSurface,
    },
};
use xkbcommon::xkb;

use super::{Input, queue, text_input::pressed_by};
use crate::{
    display::Heard,
    view::{Keystroke, Modifiers},
};

pub(super) fn release_keyboard(heard: &mut Heard, gone: &WlKeyboard) {
    if heard.keys.focus_keyboard.as_ref() == Some(&gone.id()) {
        heard.keys.focus_keyboard = None;
        heard.keys.stop_repeating();
        if let Some(compose) = &mut heard.keys.compose {
            compose.reset();
        }
        if let Some(surface) = heard.keys.focus.take() {
            queue(heard, &surface, Input::Focused(false));
        }
    }
    gone.release();
}

#[derive(Default)]
pub(crate) struct Keys {
    state: Option<xkb::State>,
    compose: Option<xkb::compose::State>,
    pub(crate) focus: Option<WlSurface>,
    focus_keyboard: Option<ObjectId>,
    pub(crate) serial: Option<u32>,
    rate: u32,
    delay: Duration,
    pub(crate) repeating: Option<Repeating>,
    /// The key that repeats changed since the timer was last set.
    pub(crate) rearm: bool,
    pub(crate) caps_lock: bool,
}

#[derive(Clone)]
pub(crate) struct Repeating {
    pub(crate) surface: WlSurface,
    pub(crate) keystroke: Keystroke,
    pub(super) code: xkb::Keycode,
    pub(crate) delay: Duration,
    pub(crate) every: Duration,
}

impl Keys {
    fn stop_repeating(&mut self) {
        if self.repeating.take().is_some() {
            self.rearm = true;
        }
    }

    pub(crate) fn modifiers(&self) -> Modifiers {
        let Some(state) = &self.state else {
            return Modifiers::default();
        };
        let on = |name: &str| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        Modifiers {
            shift: on(xkb::MOD_NAME_SHIFT),
            control: on(xkb::MOD_NAME_CTRL),
            alt: on(xkb::MOD_NAME_ALT),
            logo: on(xkb::MOD_NAME_LOGO),
            caps_lock: on(xkb::MOD_NAME_CAPS),
            num_lock: on(xkb::MOD_NAME_NUM),
            altgr: on("ISO_Level3_Shift") || on("Mod5"),
        }
    }

    fn keystroke_for(&self, code: xkb::Keycode, pressed: bool, repeat: bool) -> Option<Keystroke> {
        let state = self.state.as_ref()?;
        let keysym = state.key_get_one_sym(code);
        let keymap = state.get_keymap();
        let plain = keymap
            .key_get_syms_by_level(code, state.key_get_layout(code), 0)
            .first()
            .copied()
            .unwrap_or(keysym);
        let latin_keysym = latin_keysym_of(&keymap, code);
        let text = state.key_get_utf8(code);
        Some(Keystroke {
            keysym,
            plain,
            // Control characters, as Ctrl+A or Return make, type nothing.
            text: if text.chars().any(char::is_control) {
                String::new()
            } else {
                text
            },
            modifiers: self.modifiers(),
            pressed,
            repeat,
            keycode: code.raw().saturating_sub(8),
            latin_keysym,
        })
    }

    fn keystroke(&mut self, code: xkb::Keycode, pressed: bool) -> Option<Keystroke> {
        let mut stroke = self.keystroke_for(code, pressed, false)?;
        if pressed
            && let Some(compose) = &mut self.compose
            && compose.feed(stroke.keysym) == xkb::compose::FeedResult::Accepted
        {
            match compose.status() {
                xkb::compose::Status::Composing => stroke.text.clear(),
                xkb::compose::Status::Composed => {
                    if let Some(composed_sym) = compose.keysym() {
                        stroke.keysym = composed_sym;
                    }
                    if let Some(utf8) = compose.utf8() {
                        stroke.text = if utf8.chars().any(char::is_control) {
                            String::new()
                        } else {
                            utf8
                        };
                    }
                    compose.reset();
                }
                xkb::compose::Status::Cancelled => {
                    stroke.text.clear();
                    compose.reset();
                }
                xkb::compose::Status::Nothing => {}
            }
        }
        Some(stroke)
    }
}

impl Dispatch<WlKeyboard, ()> for Heard {
    fn event(
        heard: &mut Self,
        keyboard: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                heard.keys.state =
                    read_keymap(fd, size as usize).map(|keymap| xkb::State::new(&keymap));
                heard.keys.compose = make_compose_state();
                heard.keys.stop_repeating();
            }
            wl_keyboard::Event::Enter { surface, .. } => {
                heard.keys.focus = Some(surface.clone());
                heard.keys.focus_keyboard = Some(keyboard.id());
                queue(heard, &surface, Input::Focused(true));
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                if heard.keys.focus_keyboard.is_none()
                    || heard.keys.focus_keyboard.as_ref() == Some(&keyboard.id())
                {
                    heard.keys.focus = None;
                    heard.keys.focus_keyboard = None;
                    heard.keys.stop_repeating();
                    if let Some(compose) = &mut heard.keys.compose {
                        compose.reset();
                    }
                    queue(heard, &surface, Input::Focused(false));
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => keyboard_modifiers(heard, mods_depressed, mods_latched, mods_locked, group),
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                heard.keys.rate = u32::try_from(rate).unwrap_or(0);
                heard.keys.delay = Duration::from_millis(u64::try_from(delay).unwrap_or(0));
            }
            wl_keyboard::Event::Key {
                serial,
                key,
                state: WEnum::Value(state),
                ..
            } => keyboard_key(heard, serial, key, state),
            _ => {}
        }
    }
}

fn keyboard_modifiers(
    heard: &mut Heard,
    mods_depressed: u32,
    mods_latched: u32,
    mods_locked: u32,
    group: u32,
) {
    if let Some(state) = &mut heard.keys.state {
        state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
        let caps_lock = state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);
        if heard.keys.caps_lock != caps_lock {
            heard.keys.caps_lock = caps_lock;
            heard.caps_lock_changed = true;
        }
        let mods = heard.keys.modifiers();
        if let Some(surface) = heard.keys.focus.clone() {
            queue(heard, &surface, Input::Modifiers(mods));
        }
    }
}

fn keyboard_key(heard: &mut Heard, serial: u32, key: u32, state: KeyState) {
    // Evdev numbers keys 8 below xkb.
    let code = xkb::Keycode::new(key + 8);
    let pressed = state == KeyState::Pressed;
    if pressed {
        heard.keys.serial = Some(serial);
        if let Some(seat) = heard.seats.first() {
            heard.grab_serial = Some((seat.clone(), serial));
        }
        for seat in &heard.seats {
            pressed_by(seat, false);
        }
    }
    let (Some(surface), Some(keystroke)) = (
        heard.keys.focus.clone(),
        heard.keys.keystroke(code, pressed),
    ) else {
        return;
    };
    // A compositor leaving the keyboard to the program while it
    // drags has the program cancel it.
    if pressed && keystroke.keysym == xkb::Keysym::Escape && heard.taking.escape() {
        heard.changed = true;
        return;
    }
    let repeats = heard
        .keys
        .state
        .as_ref()
        .is_some_and(|state| state.get_keymap().key_repeats(code));
    if pressed {
        heard.keys.stop_repeating();
        if repeats && heard.keys.rate > 0 {
            heard.keys.repeating = Some(Repeating {
                surface: surface.clone(),
                keystroke: Keystroke {
                    repeat: true,
                    ..keystroke.clone()
                },
                code,
                delay: heard.keys.delay,
                every: Duration::from_secs(1) / heard.keys.rate,
            });
            heard.keys.rearm = true;
        }
    } else if heard
        .keys
        .repeating
        .as_ref()
        .is_some_and(|repeating| repeating.code == code)
    {
        heard.keys.stop_repeating();
    }
    queue(heard, &surface, Input::Key(keystroke));
}

pub(crate) fn repeat(heard: &mut Heard, repeating: &Repeating) {
    let keystroke = heard
        .keys
        .keystroke_for(repeating.code, true, true)
        .unwrap_or_else(|| repeating.keystroke.clone());
    queue(heard, &repeating.surface, Input::Key(keystroke));
}

fn read_keymap(fd: OwnedFd, size: usize) -> Option<xkb::Keymap> {
    // Every client is handed the same file, and so its offset.
    let mut text = vec![0; size];
    if let Err(error) = std::fs::File::from(fd).read_exact_at(&mut text, 0) {
        tracing::warn!("cannot read the keymap: {error}");
        return None;
    }
    let text = String::from_utf8_lossy(&text)
        .trim_end_matches('\0')
        .to_owned();
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_string(
        &context,
        text,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
}

pub(super) fn latin_keysym_of(keymap: &xkb::Keymap, code: xkb::Keycode) -> Option<xkb::Keysym> {
    let is_latin = |sym: xkb::Keysym| {
        let raw = sym.raw();
        (0x0020..=0x007e).contains(&raw) || (0x00a0..=0x00ff).contains(&raw)
    };
    let group0 = keymap.key_get_syms_by_level(code, 0, 0).first().copied();
    if let Some(sym) = group0
        && is_latin(sym)
    {
        return Some(sym);
    }
    let layouts = keymap.num_layouts_for_key(code);
    for layout in 1..layouts {
        if let Some(&sym) = keymap.key_get_syms_by_level(code, layout, 0).first()
            && is_latin(sym)
        {
            return Some(sym);
        }
    }
    group0
}

pub(super) fn compose_locale_from(
    lc_all: Option<std::ffi::OsString>,
    lc_ctype: Option<std::ffi::OsString>,
    lang: Option<std::ffi::OsString>,
) -> std::ffi::OsString {
    lc_all
        .filter(|v| !v.is_empty())
        .or_else(|| lc_ctype.filter(|v| !v.is_empty()))
        .or_else(|| lang.filter(|v| !v.is_empty()))
        .unwrap_or_else(|| std::ffi::OsString::from("C"))
}

fn make_compose_state() -> Option<xkb::compose::State> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let locale = compose_locale_from(
        std::env::var_os("LC_ALL"),
        std::env::var_os("LC_CTYPE"),
        std::env::var_os("LANG"),
    );
    let table =
        xkb::compose::Table::new_from_locale(&context, &locale, xkb::compose::COMPILE_NO_FLAGS)
            .ok()?;
    Some(xkb::compose::State::new(
        &table,
        xkb::compose::STATE_NO_FLAGS,
    ))
}
