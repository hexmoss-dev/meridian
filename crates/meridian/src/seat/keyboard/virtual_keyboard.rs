use std::io;

use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wayland_server::{
    Resource,
    protocol::{wl_keyboard, wl_surface::WlSurface},
};
use xkbcommon::xkb::{self, Keycode};

use super::{Keyboard, KeymapFile, SerializedModifiers, stamp};
use crate::{
    seat::{events::InputTime, serials},
    serial::Serial,
    state::State,
};

// Exceeds physical key rollover while bounding per-device held virtual keys.
const MAX_HELD_VIRTUAL_KEYS: usize = 64;

pub(super) struct Virtual {
    object: ZwpVirtualKeyboardV1,
    typed: Option<Typed>,
}

pub(super) struct Typed {
    pub(super) file: KeymapFile,
    state: xkb::State,
    pub(super) held: Vec<u32>,
    pub(super) modifiers: SerializedModifiers,
}

impl Keyboard {
    fn typed(&self, object: &ZwpVirtualKeyboardV1) -> Option<&Typed> {
        self.virtuals
            .iter()
            .find(|keyboard| keyboard.object == *object)
            .and_then(|keyboard| keyboard.typed.as_ref())
    }

    fn typed_mut(&mut self, object: &ZwpVirtualKeyboardV1) -> Option<&mut Typed> {
        self.virtuals
            .iter_mut()
            .find(|keyboard| keyboard.object == *object)
            .and_then(|keyboard| keyboard.typed.as_mut())
    }

    pub(super) fn typing(&self) -> Option<&Typed> {
        self.typed_by.as_ref().and_then(|object| self.typed(object))
    }
}

impl State {
    pub(in crate::seat) fn virtual_keyboard_added(&mut self, object: ZwpVirtualKeyboardV1) {
        self.seat.keyboard.virtuals.push(Virtual {
            object,
            typed: None,
        });
    }

    pub(in crate::seat) fn virtual_keymap(
        &mut self,
        object: &ZwpVirtualKeyboardV1,
        keymap: &xkb::Keymap,
    ) -> io::Result<()> {
        let locked = self.locked();
        let file = KeymapFile::new(keymap)?;
        let keyboard = &mut self.seat.keyboard;
        let Some(entry) = keyboard
            .virtuals
            .iter_mut()
            .find(|keyboard| keyboard.object == *object)
        else {
            return Ok(());
        };
        let mut state = xkb::State::new(keymap);
        let held = entry
            .typed
            .take()
            .map(|typed| typed.held)
            .unwrap_or_default();
        for &code in &held {
            if let Some(keycode) = code
                .checked_add(8)
                .filter(|&keycode| keycode < u32::MAX)
                .map(Keycode::new)
            {
                state.update_key(keycode, xkb::KeyDirection::Down);
            }
        }
        entry.typed = Some(Typed {
            file,
            modifiers: SerializedModifiers::of(&state),
            state,
            held,
        });
        if keyboard.typed_by.as_ref() == Some(object) && (locked || keyboard.grab.is_none()) {
            keyboard.send_focus_modifiers(Serial::next());
        }
        Ok(())
    }

    pub(in crate::seat) fn virtual_keyboard_ready(&self, object: &ZwpVirtualKeyboardV1) -> bool {
        self.seat.keyboard.typed(object).is_some()
    }

    pub(in crate::seat) fn virtual_key(
        &mut self,
        object: &ZwpVirtualKeyboardV1,
        time: u32,
        code: u32,
        pressed: bool,
    ) {
        self.seat_used();
        self.backend.log_event(
            "input",
            format_args!("virtual key={code} pressed={pressed}"),
        );
        let serial = Serial::next();
        let keyboard = &mut self.seat.keyboard;
        let Some(keycode) = code
            .checked_add(8)
            .filter(|&keycode| keycode < u32::MAX)
            .map(Keycode::new)
        else {
            return;
        };
        let Some(typed) = keyboard.typed_mut(object) else {
            return;
        };
        match (pressed, typed.held.iter().position(|&held| held == code)) {
            (true, None) if typed.held.len() < MAX_HELD_VIRTUAL_KEYS => typed.held.push(code),
            (false, Some(at)) => {
                typed.held.swap_remove(at);
            }
            _ => return,
        }
        let direction = if pressed {
            xkb::KeyDirection::Down
        } else {
            xkb::KeyDirection::Up
        };
        typed.state.update_key(keycode, direction);
        let modifiers = SerializedModifiers::of(&typed.state);
        let modifiers_changed = std::mem::replace(&mut typed.modifiers, modifiers) != modifiers;
        let text_typed = std::mem::take(&mut keyboard.text_typed);
        if keyboard.typed_by.as_ref() != Some(object) || text_typed {
            keyboard.typed_by = Some(object.clone());
            keyboard.send_focus_modifiers(serial);
        }
        let Some(focus) = keyboard.focus.clone() else {
            return;
        };
        let state = if pressed {
            wl_keyboard::KeyState::Pressed
        } else {
            wl_keyboard::KeyState::Released
        };
        for wl_keyboard in keyboard.ready_keyboards_of(&focus) {
            stamp(wl_keyboard, InputTime::from_millis(time));
            wl_keyboard.key(serial.into(), time, code, state);
        }
        serials::note(&focus, serial);
        if pressed {
            keyboard.record_press(serial, focus);
        }
        if modifiers_changed {
            keyboard.send_focus_modifiers(serial);
        }
    }

    pub(in crate::seat) fn virtual_modifiers(
        &mut self,
        object: &ZwpVirtualKeyboardV1,
        modifiers: SerializedModifiers,
    ) {
        let keyboard = &mut self.seat.keyboard;
        let Some(typed) = keyboard.typed_mut(object) else {
            return;
        };
        typed.state.update_mask(
            modifiers.depressed,
            modifiers.latched,
            modifiers.locked,
            0,
            0,
            modifiers.layout,
        );
        typed.modifiers = SerializedModifiers::of(&typed.state);
        keyboard.typed_by = Some(object.clone());
        keyboard.send_focus_modifiers(Serial::next());
    }

    pub(in crate::seat) fn virtual_keyboard_gone(&mut self, object: &ZwpVirtualKeyboardV1) {
        let keyboard = &mut self.seat.keyboard;
        let Some(at) = keyboard
            .virtuals
            .iter()
            .position(|keyboard| keyboard.object == *object)
        else {
            return;
        };
        let typing = keyboard.typed_by.as_ref() == Some(object);
        let held = keyboard.virtuals[at]
            .typed
            .as_ref()
            .map(|typed| typed.held.clone())
            .unwrap_or_default();
        if !held.is_empty()
            && let Some(focus) = &keyboard.focus
        {
            let time = InputTime::now();
            for code in held {
                let serial = Serial::next();
                for wl_keyboard in keyboard.ready_keyboards_of(focus) {
                    stamp(wl_keyboard, time);
                    wl_keyboard.key(
                        serial.into(),
                        time.millis(),
                        code,
                        wl_keyboard::KeyState::Released,
                    );
                }
                serials::note(focus, serial);
            }
        }
        keyboard.virtuals.swap_remove(at);
        if typing {
            keyboard.typed_by = None;
            keyboard.send_focus_modifiers(Serial::next());
        }
    }

    pub(crate) fn type_in_own_keymaps(&mut self, text: &str) -> io::Result<()> {
        self.seat_used();
        let time = InputTime::now();
        let keyboard = &mut self.seat.keyboard;
        let Some(focus) = keyboard.focus.clone().filter(WlSurface::is_alive) else {
            return Err(io::Error::other("nothing has the keyboard"));
        };
        for stretch in keyboard.text_keys.stretches(text) {
            if let Some(keymap) = stretch.keymap {
                let keymap = xkb::Keymap::new_from_string(
                    &keyboard.context,
                    keymap,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                )
                .ok_or_else(|| io::Error::other("xkbcommon compiled no keymap"))?;
                keyboard.text_keymap = Some(KeymapFile::new(&keymap)?);
            }
            let Some(file) = &keyboard.text_keymap else {
                continue;
            };
            let client_keyboards = keyboard
                .resources
                .iter()
                .filter(|wl_keyboard| wl_keyboard.id().same_client_as(&focus.id()))
                .cloned()
                .collect::<Vec<_>>();
            let serial = Serial::next();
            for wl_keyboard in &client_keyboards {
                file.ready(wl_keyboard);
                SerializedModifiers::default().send(wl_keyboard, serial);
            }
            serials::note(&focus, serial);
            for code in stretch.codes {
                for key_state in [
                    wl_keyboard::KeyState::Pressed,
                    wl_keyboard::KeyState::Released,
                ] {
                    let serial = Serial::next();
                    for wl_keyboard in &client_keyboards {
                        stamp(wl_keyboard, time);
                        wl_keyboard.key(serial.into(), time.millis(), code, key_state);
                    }
                    serials::note(&focus, serial);
                    if key_state == wl_keyboard::KeyState::Pressed {
                        keyboard.record_press(serial, focus.clone());
                    }
                }
            }
        }
        keyboard.text_typed = true;
        Ok(())
    }
}
