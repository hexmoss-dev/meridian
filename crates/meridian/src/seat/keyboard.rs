//! The keyboard: its keymap, the keys and modifiers the surface with the
//! keyboard hears of, and which surface that is.

mod keymap;
mod virtual_keyboard;

use std::{collections::VecDeque, io, sync::atomic::AtomicU64};

use wayland_protocols_misc::{
    zwp_input_method_v2::server::zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
    zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_server::{
    Client, DataInit, DisplayHandle, Resource,
    backend::ClientId,
    protocol::{
        wl_keyboard::{self, KeymapFormat, WlKeyboard},
        wl_surface::WlSurface,
    },
};

pub use xkbcommon::xkb::{self, Keycode, Keysym};

pub use self::keymap::{
    Changed, KeySyms, KeymapFile, LedState, ModifiersState, SerializedModifiers, XkbConfig,
};
use self::virtual_keyboard::Virtual;
use super::{
    events::{InputTime, KeyState},
    serials,
    timestamps::Stamps,
};
use crate::{dispatch::Requests, serial::Serial, state::State};

// Bounds typeahead key-press serials retained on the focused client so a popup
// grab using an earlier key press succeeds when follow-up keys arrive before
// the grab request.
const MAX_RECENT_KEY_PRESSES: usize = 8;

#[derive(Debug)]
enum Grab {
    Method(ZwpInputMethodKeyboardGrabV2),
}

/// Keys told to a surface apart from the one with the keyboard, with modifiers
/// of their own: those at a PC whose session a stream has, for its lock.
pub struct KeysAside {
    state: xkb::State,
    surface: Option<WlSurface>,
    held: Vec<Keycode>,
}

pub struct Keyboard {
    context: xkb::Context,
    keymap: xkb::Keymap,
    state: xkb::State,
    file: KeymapFile,
    resources: Vec<WlKeyboard>,
    focus: Option<WlSurface>,
    last_enter: Option<Serial>,
    focus_moved: Option<Serial>,
    last_press: Option<(Serial, WlSurface)>,
    recent_presses: VecDeque<(Serial, WlSurface)>,
    held: Vec<Keycode>,
    forwarded: Vec<Keycode>,
    modifiers: ModifiersState,
    leds: LedState,
    repeat: (i32, i32),
    grab: Option<Grab>,
    virtuals: Vec<Virtual>,
    typed_by: Option<ZwpVirtualKeyboardV1>,
    text_keys: meridian_typing::TextKeys,
    text_keymap: Option<KeymapFile>,
    text_typed: bool,
}

impl Keyboard {
    pub fn new(config: XkbConfig<'_>, rate: i32, delay: i32) -> io::Result<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = config.compile(&context)?;
        let state = xkb::State::new(&keymap);
        let file = KeymapFile::new(&keymap)?;
        Ok(Self {
            modifiers: ModifiersState::of(&state),
            leds: LedState::of(&state),
            context,
            keymap,
            state,
            file,
            resources: Vec::new(),
            focus: None,
            last_enter: None,
            focus_moved: None,
            last_press: None,
            recent_presses: VecDeque::new(),
            held: Vec::new(),
            forwarded: Vec::new(),
            repeat: (rate, delay),
            grab: None,
            virtuals: Vec::new(),
            typed_by: None,
            text_keys: meridian_typing::TextKeys::default(),
            text_keymap: None,
            text_typed: false,
        })
    }

    pub fn current_focus(&self) -> Option<&WlSurface> {
        self.focus.as_ref()
    }

    #[cfg(test)]
    pub fn last_enter(&self) -> Option<Serial> {
        self.last_enter
    }

    /// Serial of the latest explicit keyboard focus change, ignoring focus
    /// restored to the active window when a grabbed menu popup closes.
    pub fn last_focus_change(&self) -> Option<Serial> {
        self.focus_moved
    }

    pub fn last_press(&self) -> Option<&(Serial, WlSurface)> {
        self.last_press.as_ref()
    }

    pub(super) fn record_press(&mut self, serial: Serial, focus: WlSurface) {
        self.last_press = Some((serial, focus.clone()));
        if self
            .recent_presses
            .back()
            .is_some_and(|(_, previous)| !previous.id().same_client_as(&focus.id()))
        {
            self.recent_presses.clear();
        }
        if self.recent_presses.len() >= MAX_RECENT_KEY_PRESSES {
            self.recent_presses.pop_front();
        }
        self.recent_presses.push_back((serial, focus));
    }

    pub fn has_recent_press(&self, serial: Serial, surface: &WlSurface) -> bool {
        self.recent_presses
            .iter()
            .any(|(pressed, focus)| *pressed == serial && focus.id().same_client_as(&surface.id()))
    }

    pub(super) fn consume_presses_through(&mut self, serial: Serial) {
        while self
            .recent_presses
            .front()
            .is_some_and(|(pressed, _)| serial.is_no_older_than(*pressed))
        {
            self.recent_presses.pop_front();
        }
    }

    pub fn modifier_state(&self) -> ModifiersState {
        self.modifiers
    }

    pub fn led_state(&self) -> LedState {
        self.leds
    }

    pub fn keymap(&self) -> &xkb::Keymap {
        &self.keymap
    }

    /// The layouts, in order.
    pub fn layouts(&self) -> impl Iterator<Item = u32> + use<> {
        0..self.keymap.num_layouts()
    }

    pub fn layout_name(&self, layout: u32) -> &str {
        self.keymap.layout_get_name(layout)
    }

    pub fn active_layout(&self) -> u32 {
        self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE)
    }

    /// The symbols of a key on the first level of a layout.
    pub fn raw_syms_in_layout(&self, code: Keycode, layout: u32) -> &[Keysym] {
        self.keymap.key_get_syms_by_level(code, layout, 0)
    }

    /// The key that gives a symbol in the layout in effect, on any level.
    pub fn keycode_for_keysym(&self, keysym: Keysym) -> Option<Keycode> {
        let layout = self.active_layout();
        let mut found = None;
        self.keymap.key_for_each(|keymap, code| {
            if found.is_some() {
                return;
            }
            for level in 0..keymap.num_levels_for_key(code, layout) {
                if keymap
                    .key_get_syms_by_level(code, layout, level)
                    .contains(&keysym)
                {
                    found = Some(code);
                    return;
                }
            }
        });
        found
    }

    /// The key that types a symbol in the layout in effect, and whether it
    /// takes Shift: levels past those are reached by holding what a client
    /// might take for a shortcut.
    pub fn key_typing(&self, keysym: Keysym) -> Option<(Keycode, bool)> {
        let layout = self.active_layout();
        let mut found = None;
        self.keymap.key_for_each(|keymap, code| {
            let has = |level| {
                keymap
                    .key_get_syms_by_level(code, layout, level)
                    .contains(&keysym)
            };
            if has(0) && found.is_none_or(|(_, shifted)| shifted) {
                found = Some((code, false));
            } else if has(1) && found.is_none() {
                found = Some((code, true));
            }
        });
        found
    }

    pub fn key_syms(&self, code: Keycode) -> KeySyms {
        let layout = self.state.key_get_layout(code);
        let raw = self.keymap.key_get_syms_by_level(code, layout, 0).to_vec();
        let latin = raw.first().copied().and_then(|first| {
            if first
                .key_char()
                .is_none_or(|character| character.is_ascii())
            {
                return Some(first);
            }
            self.layouts()
                .filter(|&other| other != layout)
                .find_map(|other| {
                    self.raw_syms_in_layout(code, other)
                        .first()
                        .copied()
                        .filter(|sym| {
                            sym.key_char()
                                .is_some_and(|key| key.is_ascii() && !key.is_ascii_control())
                        })
                })
                .or(Some(first))
        });
        let shifted_digit = self
            .keymap
            .key_get_syms_by_level(code, layout, 1)
            .first()
            .copied()
            .filter(|sym| sym.key_char().is_some_and(|ch| ch.is_ascii_digit()));
        KeySyms {
            modified: self.state.key_get_syms(code).to_vec(),
            raw,
            latin,
            shifted_digit,
        }
    }

    #[cfg(test)]
    pub(crate) fn update_key_for_test(&mut self, code: Keycode, state: KeyState) {
        let _ = self.update_key(code, state);
    }

    #[cfg(test)]
    pub(crate) fn select_layout_for_test(&mut self, layout: u32) {
        let modifiers = self.modifiers.serialized;
        let _ = self.set_mask(
            modifiers.depressed,
            modifiers.latched,
            modifiers.locked,
            layout % self.keymap.num_layouts().max(1),
        );
    }

    fn update_key(&mut self, code: Keycode, state: KeyState) -> Option<Changed> {
        let direction = match state {
            KeyState::Pressed if self.held.contains(&code) => return None,
            KeyState::Pressed => {
                self.held.push(code);
                xkb::KeyDirection::Down
            }
            KeyState::Released => {
                let at = self.held.iter().position(|&held| held == code)?;
                self.held.swap_remove(at);
                xkb::KeyDirection::Up
            }
        };
        let components = self.state.update_key(code, direction);
        Some(self.state_changed(components))
    }

    fn state_changed(&mut self, components: xkb::StateComponent) -> Changed {
        let modifiers = components != 0 && {
            let now = ModifiersState::of(&self.state);
            std::mem::replace(&mut self.modifiers, now) != now
        };
        let leds = {
            let now = LedState::of(&self.state);
            std::mem::replace(&mut self.leds, now) != now
        };
        Changed { modifiers, leds }
    }

    fn source_file(&self) -> &KeymapFile {
        self.typing().map_or(&self.file, |typed| &typed.file)
    }

    /// Keys to tell apart from the keyboard's own, in the layout in use and
    /// with its Caps Lock and Num Lock.
    pub fn keys_aside(&self) -> KeysAside {
        let mut state = xkb::State::new(&self.keymap);
        let modifiers = self.modifiers.serialized;
        state.update_mask(0, 0, modifiers.locked, 0, 0, modifiers.layout);
        KeysAside {
            state,
            surface: None,
            held: Vec::new(),
        }
    }

    /// Leaves the surface last entered by `keys` and drops held key tracking.
    pub fn leave_aside(&self, keys: &mut KeysAside) {
        keys.held.clear();
        if let Some(surface) = keys.surface.take() {
            self.leave(&surface, Serial::next());
        }
    }

    /// Tells `surface` of a key, the keyboard coming to it first if it has
    /// not. The keyboard's own focus knows nothing of it.
    pub fn send_aside(
        &self,
        keys: &mut KeysAside,
        surface: &WlSurface,
        code: Keycode,
        state: KeyState,
        time: InputTime,
    ) {
        let direction = match state {
            KeyState::Pressed if keys.held.contains(&code) => return,
            KeyState::Pressed => {
                keys.held.push(code);
                xkb::KeyDirection::Down
            }
            KeyState::Released => {
                let Some(at) = keys.held.iter().position(|&held| held == code) else {
                    return;
                };
                keys.held.swap_remove(at);
                xkb::KeyDirection::Up
            }
        };
        let seat_mods = self.modifiers.serialized;
        let current_mods = SerializedModifiers::of(&keys.state);
        if current_mods.layout != seat_mods.layout {
            keys.state.update_mask(
                current_mods.depressed,
                current_mods.latched,
                current_mods.locked,
                0,
                0,
                seat_mods.layout,
            );
        }
        let serial = Serial::next();
        if keys.surface.as_ref() != Some(surface) {
            if let Some(old) = keys.surface.replace(surface.clone()) {
                self.leave(&old, Serial::next());
            }
            let modifiers = SerializedModifiers::of(&keys.state);
            for keyboard in self.ready_keyboards_of(surface) {
                keyboard.enter(serial.into(), surface, Vec::new());
                modifiers.send(keyboard, serial);
            }
        }
        let changed = keys.state.update_key(code, direction);
        let wayland_state = match state {
            KeyState::Pressed => wl_keyboard::KeyState::Pressed,
            KeyState::Released => wl_keyboard::KeyState::Released,
        };
        let modifiers = SerializedModifiers::of(&keys.state);
        for keyboard in self.ready_keyboards_of(surface) {
            stamp(keyboard, time);
            keyboard.key(serial.into(), time.millis(), code.raw() - 8, wayland_state);
            if changed != 0 {
                modifiers.send(keyboard, serial);
            }
        }
        serials::note(surface, serial);
    }

    fn source_modifiers(&self) -> SerializedModifiers {
        self.typing()
            .map_or(self.modifiers.serialized, |typed| typed.modifiers)
    }

    fn ready_keyboards_of<'a>(
        &'a self,
        surface: &'a WlSurface,
    ) -> impl Iterator<Item = &'a WlKeyboard> {
        let file = self.source_file();
        let alive = surface.is_alive();
        self.resources
            .iter()
            .filter(move |keyboard| alive && keyboard.id().same_client_as(&surface.id()))
            .inspect(move |keyboard| file.ready(keyboard))
    }

    fn send_modifiers(&self, serial: Serial, locked: bool) {
        match self.grab.as_ref().filter(|_| !locked) {
            Some(Grab::Method(grab)) => {
                let modifiers = self.modifiers.serialized;
                grab.modifiers(
                    serial.into(),
                    modifiers.depressed,
                    modifiers.latched,
                    modifiers.locked,
                    modifiers.layout,
                );
            }
            None => self.send_focus_modifiers(serial),
        }
    }

    fn send_focus_modifiers(&self, serial: Serial) {
        let Some(focus) = &self.focus else {
            return;
        };
        let modifiers = self.source_modifiers();
        for keyboard in self.ready_keyboards_of(focus) {
            modifiers.send(keyboard, serial);
        }
        serials::note(focus, serial);
    }

    fn entered_keys(&self) -> Vec<u8> {
        match self.typing() {
            Some(typed) => typed
                .held
                .iter()
                .flat_map(|code| code.to_ne_bytes())
                .collect(),
            None => self
                .forwarded
                .iter()
                .flat_map(|code| (code.raw() - 8).to_ne_bytes())
                .collect(),
        }
    }

    fn enter(&mut self, surface: &WlSurface, serial: Serial, record_focus_change: bool) {
        let keys = self.entered_keys();
        let modifiers = self.source_modifiers();
        for keyboard in self.ready_keyboards_of(surface) {
            keyboard.enter(serial.into(), surface, keys.clone());
            modifiers.send(keyboard, serial);
        }
        serials::note(surface, serial);
        self.last_enter = Some(serial);
        if record_focus_change {
            self.focus_moved = Some(serial);
        }
    }

    fn leave(&self, surface: &WlSurface, serial: Serial) {
        if !surface.is_alive() {
            return;
        }
        for keyboard in self
            .resources
            .iter()
            .filter(|keyboard| keyboard.id().same_client_as(&surface.id()))
        {
            keyboard.leave(serial.into(), surface);
        }
        serials::note(surface, serial);
    }

    fn set_keymap(&mut self, keymap: xkb::Keymap) -> io::Result<Changed> {
        let file = KeymapFile::new(&keymap)?;
        // Bits name other modifiers in another keymap, so the locks are
        // carried by name.
        let mut locked = 0;
        for (name, on) in [
            (xkb::MOD_NAME_NUM, self.modifiers.num_lock),
            (xkb::MOD_NAME_CAPS, self.modifiers.caps_lock),
        ] {
            let bit = keymap.mod_get_index(name);
            if on && bit != xkb::MOD_INVALID {
                locked |= 1 << bit;
            }
        }
        let layout = self
            .active_layout()
            .min(keymap.num_layouts().saturating_sub(1));
        let mut state = xkb::State::new(&keymap);
        // Keycodes are evdev's in every keymap, so the keys held are held in
        // the new one too.
        for &code in &self.held {
            state.update_key(code, xkb::KeyDirection::Down);
        }
        state.update_mask(
            state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            state.serialize_mods(xkb::STATE_MODS_LATCHED),
            locked,
            0,
            0,
            layout,
        );
        self.keymap = keymap;
        self.state = state;
        self.file = file;
        if self.typed_by.is_none() {
            for keyboard in &self.resources {
                self.file.send(keyboard);
            }
        }
        Ok(self.state_changed(xkb::STATE_MODS_EFFECTIVE))
    }

    fn set_mask(&mut self, depressed: u32, latched: u32, locked: u32, layout: u32) -> Changed {
        let components = self
            .state
            .update_mask(depressed, latched, locked, 0, 0, layout);
        self.state_changed(components)
    }
}

impl State {
    pub(crate) fn update_key(
        &mut self,
        code: Keycode,
        state: KeyState,
    ) -> Option<(Changed, KeySyms)> {
        let changed = self.seat.keyboard.update_key(code, state)?;
        let syms = self.seat.keyboard.key_syms(code);
        if changed.leds {
            self.backend.update_leds(self.seat.keyboard.leds);
        }
        Some((changed, syms))
    }

    pub(crate) fn forward_key(
        &mut self,
        code: Keycode,
        state: KeyState,
        serial: Serial,
        time: InputTime,
        changed: Changed,
    ) {
        let locked = self.locked();
        let keyboard = &mut self.seat.keyboard;
        match state {
            KeyState::Pressed => keyboard.forwarded.push(code),
            KeyState::Released => keyboard.forwarded.retain(|&held| held != code),
        }
        let wayland_state = match state {
            KeyState::Pressed => wl_keyboard::KeyState::Pressed,
            KeyState::Released => wl_keyboard::KeyState::Released,
        };
        let mut pressed_surface = None;
        match keyboard.grab.as_ref().filter(|_| !locked) {
            Some(Grab::Method(grab)) => {
                grab.key(serial.into(), time.millis(), code.raw() - 8, wayland_state);
            }
            None => {
                let text_typed = std::mem::take(&mut keyboard.text_typed);
                if keyboard.typed_by.take().is_some() || text_typed {
                    keyboard.send_focus_modifiers(serial);
                }
                if let Some(focus) = keyboard.focus.clone() {
                    for wl_keyboard in keyboard.ready_keyboards_of(&focus) {
                        stamp(wl_keyboard, time);
                        wl_keyboard.key(
                            serial.into(),
                            time.millis(),
                            code.raw() - 8,
                            wayland_state,
                        );
                    }
                    serials::note(&focus, serial);
                    if state == KeyState::Pressed {
                        keyboard.record_press(serial, focus.clone());
                        pressed_surface = Some(focus);
                    }
                }
            }
        }
        if changed.modifiers {
            keyboard.send_modifiers(serial, locked);
        }
        if let Some(surface) = pressed_surface {
            self.note_layer_press(&surface, serial);
        }
    }

    pub(crate) fn tell_modifiers(&self, changed: Changed) {
        let locked = self.locked();
        let keyboard = &self.seat.keyboard;
        let grabbed = !locked && keyboard.grab.is_some();
        if changed.modifiers && (grabbed || keyboard.typed_by.is_none()) {
            keyboard.send_modifiers(Serial::next(), locked);
        }
        if changed.modifiers && self.protocols.input_capture.taken() {
            self.input_capture_send_modifiers();
        }
    }

    pub(crate) fn release_held_keys(&mut self, time: InputTime) {
        if let Some(repeat) = self.runtime.shell_actions.repeat.take() {
            self.loop_handle.remove(repeat);
        }
        self.keys.super_tap = crate::keyboard::SuperTap::Up;
        self.pointer.workspace_scroll = 0.0;
        let held: Vec<Keycode> = self.seat.keyboard.held.clone();
        let mut modifiers_changed = false;
        let no_change = Changed {
            modifiers: false,
            leds: false,
        };
        for code in held {
            let was_forwarded = self.seat.keyboard.forwarded.contains(&code);
            let Some((changed, _)) = self.update_key(code, KeyState::Released) else {
                continue;
            };
            modifiers_changed |= changed.modifiers;
            if was_forwarded {
                self.forward_key(code, KeyState::Released, Serial::next(), time, no_change);
            }
        }
        let leftover: Vec<Keycode> = self.seat.keyboard.forwarded.clone();
        for code in leftover {
            self.forward_key(code, KeyState::Released, Serial::next(), time, no_change);
        }
        if modifiers_changed {
            self.tell_modifiers(Changed {
                modifiers: true,
                leds: false,
            });
        }
        for code in std::mem::take(&mut self.keys.taken_keys) {
            self.keys.global_shortcuts.release(code, time.millis());
        }
    }

    pub(crate) fn set_keyboard_focus(&mut self, focus: Option<WlSurface>) {
        self.set_keyboard_focus_with(focus, true);
    }

    pub(crate) fn set_keyboard_focus_with(
        &mut self,
        focus: Option<WlSurface>,
        record_focus_change: bool,
    ) {
        let keyboard = &mut self.seat.keyboard;
        if keyboard.focus == focus {
            return;
        }
        let serial = Serial::next();
        let left = keyboard.focus.take();
        if let Some(left) = &left {
            keyboard.leave(left, serial);
        }
        let same_client = left
            .as_ref()
            .zip(focus.as_ref())
            .is_some_and(|(left, entered)| left.id().same_client_as(&entered.id()));
        if !same_client {
            keyboard.recent_presses.clear();
        }
        keyboard.last_enter = None;
        if record_focus_change {
            keyboard.focus_moved = None;
        }
        keyboard.text_typed = false;
        if let Some(entered) = &focus {
            keyboard.enter(entered, serial, record_focus_change);
        }
        let focused = focus.clone();
        keyboard.focus = focus;
        if let Some(left) = left {
            self.clear_text_loupe_for(&left);
        }
        self.keyboard_focus_changed(focused.as_ref());
    }

    fn keyboard_focus_changed(&mut self, focused: Option<&WlSurface>) {
        self.text_input_focus(focused);
        let client = focused.and_then(|surface| self.display.get_client(surface.id()).ok());
        self.selection_focus(client.map(|client| client.id()));
        self.focus_x11(focused);
        self.shortcuts_follow_focus(focused);
    }

    pub(crate) fn grab_keyboard_for(&mut self, grab: ZwpInputMethodKeyboardGrabV2) {
        if self.locked() {
            return;
        }
        let keyboard = &mut self.seat.keyboard;
        grab.keymap(
            KeymapFormat::XkbV1,
            keyboard.file.fd(),
            keyboard.file.size(),
        );
        let (rate, delay) = keyboard.repeat;
        grab.repeat_info(rate, delay);
        let modifiers = keyboard.modifiers.serialized;
        grab.modifiers(
            Serial::next().into(),
            modifiers.depressed,
            modifiers.latched,
            modifiers.locked,
            modifiers.layout,
        );
        keyboard.grab = Some(Grab::Method(grab));
    }

    pub(crate) fn ungrab_keyboard_for(&mut self, grab: &ZwpInputMethodKeyboardGrabV2) {
        let keyboard = &mut self.seat.keyboard;
        if matches!(&keyboard.grab, Some(Grab::Method(held)) if held == grab) {
            keyboard.grab = None;
        }
    }

    pub(crate) fn unset_keyboard_grab(&mut self) {
        self.seat.keyboard.grab = None;
    }

    pub(crate) fn set_xkb_config(&mut self, config: XkbConfig<'_>) -> io::Result<()> {
        let locked = self.locked();
        let keyboard = &mut self.seat.keyboard;
        let keymap = config.compile(&keyboard.context)?;
        keyboard.set_keymap(keymap)?;
        if !locked && let Some(Grab::Method(grab)) = &keyboard.grab {
            grab.keymap(
                KeymapFormat::XkbV1,
                keyboard.file.fd(),
                keyboard.file.size(),
            );
        }
        self.backend.update_leds(self.seat.keyboard.leds);
        self.eis_keymap_changed();
        self.input_capture_keymap_changed();
        // Modifiers follow a keymap whatever they are, as their bits may
        // mean others in it.
        self.tell_modifiers(Changed {
            modifiers: true,
            leds: false,
        });
        Ok(())
    }

    pub(crate) fn set_repeat(&mut self, rate: i32, delay: i32) {
        let locked = self.locked();
        let keyboard = &mut self.seat.keyboard;
        keyboard.repeat = (rate, delay);
        for wl_keyboard in &keyboard.resources {
            if wl_keyboard.version() >= 4 {
                wl_keyboard.repeat_info(rate, delay);
            }
        }
        if !locked && let Some(Grab::Method(grab)) = &keyboard.grab {
            grab.repeat_info(rate, delay);
        }
    }

    pub(crate) fn set_layout(&mut self, layout: u32) {
        let keyboard = &mut self.seat.keyboard;
        let count = keyboard.keymap.num_layouts().max(1);
        let modifiers = keyboard.modifiers.serialized;
        let changed = keyboard.set_mask(
            modifiers.depressed,
            modifiers.latched,
            modifiers.locked,
            layout % count,
        );
        self.tell_modifiers(changed);
    }

    pub(crate) fn cycle_layout(&mut self, backward: bool) {
        let keyboard = &self.seat.keyboard;
        let count = keyboard.keymap.num_layouts().max(1);
        let active = keyboard.active_layout();
        let next = if backward {
            (active + count - 1) % count
        } else {
            (active + 1) % count
        };
        self.set_layout(next);
    }

    pub(crate) fn set_lock_modifiers(&mut self, num_lock: bool, caps_lock: bool) {
        let keyboard = &mut self.seat.keyboard;
        let index = |name| keyboard.keymap.mod_get_index(name);
        let mut locked = keyboard.modifiers.serialized.locked;
        for (name, on) in [
            (xkb::MOD_NAME_NUM, num_lock),
            (xkb::MOD_NAME_CAPS, caps_lock),
        ] {
            let bit = index(name);
            if bit == xkb::MOD_INVALID {
                continue;
            }
            if on {
                locked |= 1 << bit;
            } else {
                locked &= !(1 << bit);
            }
        }
        let modifiers = keyboard.modifiers.serialized;
        let changed = keyboard.set_mask(
            modifiers.depressed,
            modifiers.latched,
            locked,
            modifiers.layout,
        );
        if changed.leds {
            self.backend.update_leds(self.seat.keyboard.leds);
        }
        self.tell_modifiers(changed);
    }

    pub(super) fn keyboard_bound(&mut self, wl_keyboard: WlKeyboard) {
        let keyboard = &mut self.seat.keyboard;
        keyboard.source_file().send(&wl_keyboard);
        if wl_keyboard.version() >= 4 {
            let (rate, delay) = keyboard.repeat;
            wl_keyboard.repeat_info(rate, delay);
        }
        if let Some(focus) = keyboard.focus.clone()
            && wl_keyboard.id().same_client_as(&focus.id())
        {
            let serial = keyboard.last_enter.unwrap_or_else(Serial::next);
            wl_keyboard.enter(serial.into(), &focus, keyboard.entered_keys());
            keyboard.source_modifiers().send(&wl_keyboard, serial);
        }
        keyboard.resources.push(wl_keyboard);
    }
}

#[derive(Debug, Default)]
pub(super) struct KeyboardData {
    keymap: AtomicU64,
    pub(super) stamps: Stamps,
}

fn stamp(wl_keyboard: &WlKeyboard, time: InputTime) {
    if let Some(data) = wl_keyboard.data::<KeyboardData>() {
        data.stamps.stamp(time);
    }
}

impl Requests<WlKeyboard> for KeyboardData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WlKeyboard,
        _request: wl_keyboard::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &WlKeyboard) {
        state
            .seat
            .keyboard
            .resources
            .retain(|keyboard| keyboard != resource);
    }
}
