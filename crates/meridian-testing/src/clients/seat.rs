use std::{
    os::unix::fs::FileExt,
    sync::{Arc, Mutex},
};

use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::GlobalListContents,
    protocol::{
        wl_keyboard::{self, WlKeyboard},
        wl_pointer::{self, WlPointer},
        wl_registry::WlRegistry,
        wl_seat::{self, WlSeat},
        wl_touch::{self, WlTouch},
    },
};
use wayland_protocols::{
    wp::relative_pointer::zv1::client::zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    wp::text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{self, ContentPurpose, ZwpTextInputV3},
    },
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
};
use xkbcommon::xkb;

use super::{
    surface::{Running, connect, ignore_events},
    xdg::WindowClient,
};
use crate::Compositor;

/// What reached a window, with positions on its surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    Key {
        code: u32,
        pressed: bool,
    },
    Motion {
        x: f64,
        y: f64,
    },
    Button {
        code: u32,
        pressed: bool,
    },
    Axis {
        vertical: bool,
        value: f64,
    },
    AxisStop {
        vertical: bool,
    },
    /// In 120ths of a detent.
    AxisDiscrete {
        vertical: bool,
        value: i32,
    },
    TouchDown {
        x: f64,
        y: f64,
    },
    TouchMotion {
        x: f64,
        y: f64,
    },
    TouchUp,
    /// How the pointer moved, while the window has it locked.
    Moved {
        x: f64,
        y: f64,
    },
}

#[derive(Default)]
pub(super) struct Typed {
    pub(super) text: String,
    cursor: usize,
    pub(super) pressed: Vec<String>,
}

impl Typed {
    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn at(&self, cursor: usize) -> usize {
        self.text
            .char_indices()
            .nth(cursor)
            .map_or(self.text.len(), |(at, _)| at)
    }

    fn insert(&mut self, text: &str) {
        let at = self.at(self.cursor);
        self.text.insert_str(at, text);
        self.cursor += text.chars().count();
    }

    fn delete(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            let at = self.at(self.cursor);
            self.text.remove(at);
        }
    }

    fn delete_before(&mut self, bytes: usize) {
        let end = self.at(self.cursor);
        let mut start = end.saturating_sub(bytes);
        while !self.text.is_char_boundary(start) {
            start -= 1;
        }
        self.cursor -= self.text[start..end].chars().count();
        self.text.replace_range(start..end, "");
    }

    fn delete_word(&mut self) {
        let before: Vec<char> = self.text.chars().take(self.cursor).collect();
        let spaces = before
            .iter()
            .rev()
            .take_while(|c| c.is_whitespace())
            .count();
        let word = before
            .iter()
            .rev()
            .skip(spaces)
            .take_while(|c| !c.is_whitespace())
            .count();
        for _ in 0..spaces + word {
            self.delete();
        }
    }
}

impl Dispatch<WlSeat, ()> for WindowClient {
    fn event(
        client: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        {
            if capabilities.contains(wl_seat::Capability::Keyboard) && client.keyboard.is_none() {
                client.keyboard = Some(seat.get_keyboard(handle, ()));
                if let Some(text_inputs) = &client.text_inputs {
                    text_inputs.get_text_input(seat, handle, ());
                }
            }
            if capabilities.contains(wl_seat::Capability::Pointer) && client.pointer.is_none() {
                client.pointer = Some(seat.get_pointer(handle, ()));
            }
            if capabilities.contains(wl_seat::Capability::Touch) && client.touch.is_none() {
                client.touch = Some(seat.get_touch(handle, ()));
            }
        }
    }
}

impl WindowClient {
    fn heard(&self, input: Input) {
        self.input.lock().expect("the input heard").push(input);
    }

    fn type_key(&self, key: u32) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let Some(keymap) = self.keymap.clone().and_then(|text| {
            xkb::Keymap::new_from_string(
                &context,
                text,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
        }) else {
            return;
        };
        let mut keys = xkb::State::new(&keymap);
        let [depressed, latched, locked, group] = self.modifiers;
        keys.update_mask(depressed, latched, locked, 0, 0, group);
        let code = xkb::Keycode::new(key + 8);
        let mut typed = self.typed.lock().expect("the text typed");
        let control = keys.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
        let mut pressed = String::new();
        for (modifier, name) in [
            (xkb::MOD_NAME_CTRL, "Control+"),
            (xkb::MOD_NAME_ALT, "Alt+"),
            (xkb::MOD_NAME_LOGO, "Super+"),
            (xkb::MOD_NAME_SHIFT, "Shift+"),
        ] {
            if keys.mod_name_is_active(modifier, xkb::STATE_MODS_EFFECTIVE) {
                pressed.push_str(name);
            }
        }
        pressed.push_str(&xkb::keysym_get_name(keys.key_get_one_sym(code)));
        typed.pressed.push(pressed);
        match keys.key_get_one_sym(code) {
            xkb::Keysym::BackSpace if control => typed.delete_word(),
            xkb::Keysym::BackSpace => typed.delete(),
            xkb::Keysym::Left => typed.cursor = typed.cursor.saturating_sub(1),
            xkb::Keysym::Right => typed.cursor = (typed.cursor + 1).min(typed.len()),
            _ => {
                let text = keys.key_get_utf8(code);
                if !text.chars().any(char::is_control) {
                    typed.insert(&text);
                }
            }
        }
        drop(typed);
        self.tell_field();
    }

    fn tell_field(&self) {
        let Some(field) = &self.field else {
            return;
        };
        if self.browser {
            return;
        }
        if self.purpose != ContentPurpose::Terminal {
            let typed = self.typed.lock().expect("the text typed");
            let cursor = u32::try_from(typed.at(typed.cursor)).unwrap_or(u32::MAX);
            field.set_surrounding_text(
                typed.text.clone(),
                cursor.cast_signed(),
                cursor.cast_signed(),
            );
        }
        field.commit();
    }

    fn tell_as_browsers_do(&mut self, field: &ZwpTextInputV3) {
        let typed = self.typed.lock().expect("the text typed");
        let cursor = i32::try_from(typed.at(typed.cursor)).unwrap_or(i32::MAX);
        let telling = (typed.text.clone(), cursor);
        drop(typed);
        if self.told.as_ref() != Some(&telling) {
            field.set_surrounding_text(telling.0.clone(), telling.1, telling.1);
            field.commit();
            self.told = Some(telling);
        }
    }
}

impl Dispatch<WlTouch, ()> for WindowClient {
    fn event(
        client: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down { x, y, .. } => client.heard(Input::TouchDown { x, y }),
            wl_touch::Event::Motion { x, y, .. } => client.heard(Input::TouchMotion { x, y }),
            wl_touch::Event::Up { .. } => client.heard(Input::TouchUp),
            _ => {}
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for WindowClient {
    fn event(
        client: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            client.heard(Input::Moved {
                x: dx_unaccel,
                y: dy_unaccel,
            });
        }
    }
}

impl Dispatch<WlPointer, ()> for WindowClient {
    fn event(
        client: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let vertical = |axis: &WEnum<wl_pointer::Axis>| {
            *axis == WEnum::Value(wl_pointer::Axis::VerticalScroll)
        };
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => client.heard(Input::Motion {
                x: surface_x,
                y: surface_y,
            }),
            wl_pointer::Event::Button { button, state, .. } => client.heard(Input::Button {
                code: button,
                pressed: state == WEnum::Value(wl_pointer::ButtonState::Pressed),
            }),
            wl_pointer::Event::Axis { axis, value, .. } => client.heard(Input::Axis {
                vertical: vertical(&axis),
                value,
            }),
            wl_pointer::Event::AxisStop { axis, .. } => client.heard(Input::AxisStop {
                vertical: vertical(&axis),
            }),
            wl_pointer::Event::AxisValue120 { axis, value120 } => {
                client.heard(Input::AxisDiscrete {
                    vertical: vertical(&axis),
                    value: value120,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for WindowClient {
    fn event(
        client: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { fd, size, .. } => {
                // Every client is handed the same file, and so its offset.
                let mut text = vec![0; size as usize];
                let _ = std::fs::File::from(fd).read_exact_at(&mut text, 0);
                client.keymap = Some(
                    String::from_utf8_lossy(&text)
                        .trim_end_matches('\0')
                        .to_owned(),
                );
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => client.modifiers = [mods_depressed, mods_latched, mods_locked, group],
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(state),
                ..
            } => {
                let pressed = state == wl_keyboard::KeyState::Pressed;
                client.heard(Input::Key { code: key, pressed });
                if pressed {
                    client.type_key(key);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for WindowClient {
    fn event(
        client: &mut Self,
        text_input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                text_input.enable();
                text_input.set_content_type(zwp_text_input_v3::ContentHint::None, client.purpose);
                client.field = Some(text_input.clone());
                if client.browser {
                    client.told = None;
                    text_input.commit();
                } else {
                    client.tell_field();
                }
            }
            zwp_text_input_v3::Event::Leave { .. } => client.field = None,
            zwp_text_input_v3::Event::CommitString { text } => client.committing = text,
            // A terminal's field, telling none of its text, has none to
            // delete either.
            zwp_text_input_v3::Event::DeleteSurroundingText { before_length, .. }
                if client.purpose != ContentPurpose::Terminal =>
            {
                client.deleting = before_length;
            }
            zwp_text_input_v3::Event::Done { .. } => {
                let mut deleting = std::mem::take(&mut client.deleting);
                if client.browser {
                    // A browser deletes by the text it told before, not by
                    // what is there.
                    let told = client.told.as_ref().map_or(0, |(_, cursor)| *cursor);
                    deleting = deleting.min(told.cast_unsigned());
                    client.tell_as_browsers_do(text_input);
                }
                let committing = client.committing.take();
                if deleting == 0 && committing.is_none() {
                    return;
                }
                let mut typed = client.typed.lock().expect("the text typed");
                typed.delete_before(deleting as usize);
                if let Some(text) = committing {
                    typed.insert(&text);
                }
                drop(typed);
                client.tell_field();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for WindowClient {
    fn event(
        _: &mut Self,
        _: &ZwpTextInputManagerV3,
        _: <ZwpTextInputManagerV3 as wayland_client::Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// An input method, as one typing a script a keyboard has no keys for: told
/// of the text field in use, and composing text in it.
pub struct InputMethod {
    method: ZwpInputMethodV2,
    heard: Arc<Mutex<Composer>>,
    running: Running,
}

/// What an input method was told of the text field in use: the text round
/// its caret, with the caret and the selection's start in it, and its
/// purpose.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextField {
    pub surrounding: Option<(String, u32, u32)>,
    pub purpose: Option<ContentPurpose>,
}

#[derive(Debug, Default)]
struct Composer {
    field: Option<TextField>,
    pending: Option<TextField>,
    done: u32,
}

impl InputMethod {
    pub fn new(compositor: &Compositor) -> Self {
        let (connection, stream, globals, queue) = connect::<InputMethodClient>(compositor);
        let handle = queue.handle();
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).expect("wl_seat");
        let manager: ZwpInputMethodManagerV2 = globals
            .bind(&handle, 1..=1, ())
            .expect("zwp_input_method_manager_v2");
        let method = manager.get_input_method(&seat, &handle, ());
        let heard = Arc::default();
        let client = InputMethodClient {
            heard: Arc::clone(&heard),
        };
        let running = Running::spawn(connection, stream, queue, client);
        running.flush();
        Self {
            method,
            heard,
            running,
        }
    }

    /// The text field in use, if any.
    pub fn field(&self) -> Option<TextField> {
        self.heard.lock().expect("what was heard").field.clone()
    }

    /// Types `text` into the text field in use.
    pub fn type_text(&self, text: &str) {
        self.method.commit_string(text.to_owned());
        self.commit();
    }

    /// Shows `text` composed in the text field in use, the caret at its
    /// end.
    pub fn compose(&self, text: &str) {
        let end = i32::try_from(text.len()).expect("a short text");
        self.method.set_preedit_string(text.to_owned(), end, end);
        self.commit();
    }

    /// Takes `before` bytes before the caret and `after` after it out of
    /// the text field in use.
    pub fn delete(&self, before: u32, after: u32) {
        self.method.delete_surrounding_text(before, after);
        self.commit();
    }

    fn commit(&self) {
        let done = self.heard.lock().expect("what was heard").done;
        self.method.commit(done);
        self.running.flush();
    }
}

struct InputMethodClient {
    heard: Arc<Mutex<Composer>>,
}

impl Dispatch<ZwpInputMethodV2, ()> for InputMethodClient {
    fn event(
        client: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut heard = client.heard.lock().expect("what was heard");
        match event {
            zwp_input_method_v2::Event::Activate => heard.pending = Some(TextField::default()),
            zwp_input_method_v2::Event::Deactivate => heard.pending = None,
            zwp_input_method_v2::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                if let Some(field) = &mut heard.pending {
                    field.surrounding = Some((text, cursor, anchor));
                }
            }
            zwp_input_method_v2::Event::ContentType { purpose, .. } => {
                if let Some(field) = &mut heard.pending {
                    field.purpose = purpose.into_result().ok();
                }
            }
            zwp_input_method_v2::Event::Done => {
                heard.done += 1;
                let heard = &mut *heard;
                heard.field.clone_from(&heard.pending);
            }
            zwp_input_method_v2::Event::Unavailable => panic!("another input method is in use"),
            _ => {}
        }
    }
}

ignore_events!(InputMethodClient: WlSeat, ZwpInputMethodManagerV2);

impl Dispatch<WlRegistry, GlobalListContents> for InputMethodClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
