//! Translation of incoming EIS input events into compositor pointer,
//! keyboard, text, and touch events, with bounded per-device held state.

use std::collections::HashSet;

use reis::{eis, request::EisRequest};

use super::{Connected, Device, SessionId};
use crate::{
    control::KeyAction,
    geometry::Point,
    keyboard::KeyOrigin,
    seat::{
        events::{Axis, AxisFrame, AxisSource, ButtonState, InputTime, KeyState},
        keyboard::{Keycode, Keysym},
    },
    state::State,
};

const DETENT: f64 = 15.0;
// Linux input-event-codes.h KEY_MAX (0x2ff); adding the XKB +8 offset stays
// within u32 and rejects out-of-range evdev keycodes.
const MAX_EVDEV_KEY: u32 = 0x2ff;
// Exceeds physical key rollover while preventing a remote client from growing
// per-device held key state without bound.
const MAX_HELD_KEYS: usize = 64;
// Matches MAX_HELD_KEYS so remote keysym tracking stays bounded per device.
const MAX_HELD_KEYSYMS: usize = 64;
// Covers multi-button mice and tablets while bounding per-device button sets.
const MAX_HELD_BUTTONS: usize = 32;
// Exceeds multi-touch hardware limits while bounding per-device touch state.
const MAX_HELD_FINGERS: usize = 32;

fn evdev_keycode(key: u32) -> Option<Keycode> {
    if key > MAX_EVDEV_KEY {
        return None;
    }
    key.checked_add(8).map(Keycode::new)
}

fn track_press(held: &mut HashSet<u32>, code: u32, pressed: bool, limit: usize) -> bool {
    if pressed {
        held.len() < limit && held.insert(code)
    } else {
        held.remove(&code)
    }
}

impl State {
    pub(super) fn eis_input(
        &mut self,
        session: SessionId,
        device: &mut Device,
        request: EisRequest,
    ) {
        let time = InputTime::now();
        // A client can send anything, and the pointer stays wherever one such
        // number puts it.
        let numbers = match &request {
            EisRequest::PointerMotion(motion) => [motion.dx, motion.dy],
            EisRequest::PointerMotionAbsolute(motion) => [motion.dx_absolute, motion.dy_absolute],
            EisRequest::ScrollDelta(scroll) => [scroll.dx, scroll.dy],
            EisRequest::TouchDown(down) => [down.x, down.y],
            EisRequest::TouchMotion(motion) => [motion.x, motion.y],
            _ => [0.0; 2],
        };
        if !numbers.iter().all(|number| number.is_finite()) {
            return;
        }
        if matches!(
            request,
            EisRequest::PointerMotion(_)
                | EisRequest::PointerMotionAbsolute(_)
                | EisRequest::Button(_)
                | EisRequest::ScrollDelta(_)
                | EisRequest::ScrollDiscrete(_)
        ) {
            self.pointer_device_used();
        }
        match request {
            EisRequest::PointerMotion(motion) => {
                let delta = Point::from((f64::from(motion.dx), f64::from(motion.dy)));
                self.pointer_moved_by(delta, delta, time);
            }
            EisRequest::PointerMotionAbsolute(motion) => {
                let at = (f64::from(motion.dx_absolute), f64::from(motion.dy_absolute));
                if let Some(at) = self.eis_to_layout(session, device, at.into()) {
                    self.pointer_moved(at, time);
                }
            }
            EisRequest::Button(button) => {
                let pressed = button.state == eis::button::ButtonState::Press;
                if pressed && !self.eis_pointer_on_window(device) {
                    return;
                }
                if track_press(
                    &mut device.buttons,
                    button.button,
                    pressed,
                    MAX_HELD_BUTTONS,
                ) {
                    let state = if pressed {
                        ButtonState::Pressed
                    } else {
                        ButtonState::Released
                    };
                    self.pointer_button(button.button, state, time);
                }
            }
            EisRequest::ScrollDelta(_)
            | EisRequest::ScrollStop(_)
            | EisRequest::ScrollCancel(_)
            | EisRequest::ScrollDiscrete(_) => self.eis_scroll(device, request, time),
            EisRequest::KeyboardKey(_) | EisRequest::TextKeysym(_) | EisRequest::TextUtf8(_) => {
                self.eis_keys(device, request, time);
            }
            EisRequest::TouchDown(_)
            | EisRequest::TouchMotion(_)
            | EisRequest::TouchUp(_)
            | EisRequest::TouchCancel(_)
            | EisRequest::Frame(_) => self.eis_touch(session, device, request, time),
            _ => {}
        }
    }

    fn eis_scroll(&mut self, device: &Device, request: EisRequest, time: InputTime) {
        if !self.eis_pointer_on_window(device) {
            return;
        }
        match request {
            EisRequest::ScrollDelta(scroll) => {
                let mut frame = AxisFrame::new(time).source(AxisSource::Finger);
                for (axis, delta) in [(Axis::Horizontal, scroll.dx), (Axis::Vertical, scroll.dy)] {
                    if delta != 0.0 {
                        frame = frame.value(axis, f64::from(delta));
                    }
                }
                self.pointer_scrolled(frame);
            }
            EisRequest::ScrollStop(reis::request::ScrollStop { x, y, .. })
            | EisRequest::ScrollCancel(reis::request::ScrollCancel { x, y, .. }) => {
                let mut frame = AxisFrame::new(time).source(AxisSource::Finger);
                for (axis, stopped) in [(Axis::Horizontal, x), (Axis::Vertical, y)] {
                    if stopped {
                        frame = frame.stop(axis);
                    }
                }
                self.pointer_scrolled(frame);
            }
            EisRequest::ScrollDiscrete(scroll) => {
                let mut frame = AxisFrame::new(time).source(AxisSource::Wheel);
                for (axis, steps) in [
                    (Axis::Horizontal, scroll.discrete_dx),
                    (Axis::Vertical, scroll.discrete_dy),
                ] {
                    if steps != 0 {
                        frame = frame
                            .value(axis, f64::from(steps) / 120.0 * DETENT)
                            .v120(axis, steps);
                    }
                }
                self.pointer_scrolled(frame);
            }
            _ => {}
        }
    }

    fn eis_keys(&mut self, device: &mut Device, request: EisRequest, time: InputTime) {
        match request {
            EisRequest::KeyboardKey(key) => {
                let Some(keycode) = evdev_keycode(key.key) else {
                    return;
                };
                let pressed = key.state == eis::keyboard::KeyState::Press;
                if track_press(&mut device.keys, key.key, pressed, MAX_HELD_KEYS) {
                    let state = if pressed {
                        KeyState::Pressed
                    } else {
                        KeyState::Released
                    };
                    self.key(keycode, state, time, KeyOrigin::Remote);
                }
            }
            EisRequest::TextKeysym(text) => {
                let pressed = text.state == eis::keyboard::KeyState::Press;
                let changed =
                    track_press(&mut device.keysyms, text.keysym, pressed, MAX_HELD_KEYSYMS);
                let action = if pressed {
                    KeyAction::Press
                } else {
                    KeyAction::Release
                };
                if changed
                    && !self.inject_keysym(Keysym::new(text.keysym), action, KeyOrigin::Remote)
                {
                    device.keysyms.remove(&text.keysym);
                }
            }
            EisRequest::TextUtf8(text) => {
                if let Err(error) = self.inject_text(&text.text, KeyOrigin::Remote) {
                    tracing::debug!("remote text was not typed: {error}");
                }
            }
            _ => {}
        }
    }

    fn eis_touch(
        &mut self,
        session: SessionId,
        device: &mut Device,
        request: EisRequest,
        time: InputTime,
    ) {
        match request {
            EisRequest::TouchDown(down) => {
                if device.fingers.contains_key(&down.touch_id)
                    || device.fingers.len() >= MAX_HELD_FINGERS
                {
                    return;
                }
                let at = (f64::from(down.x), f64::from(down.y)).into();
                if let Some(at) = self.eis_to_layout(session, device, at) {
                    let finger = self.eis.next_finger;
                    self.eis.next_finger = finger.wrapping_add(1);
                    device.fingers.insert(down.touch_id, finger);
                    device.touched = true;
                    self.touch_down(finger, at, time);
                }
            }
            EisRequest::TouchMotion(motion) => {
                let at = (f64::from(motion.x), f64::from(motion.y)).into();
                if let Some(&finger) = device.fingers.get(&motion.touch_id)
                    && let Some(at) = self.eis_to_layout(session, device, at)
                {
                    device.touched = true;
                    self.touch_moved(finger, at, time);
                }
            }
            EisRequest::TouchUp(up) => {
                if let Some(finger) = device.fingers.remove(&up.touch_id) {
                    device.touched = true;
                    self.touch_up(finger, time);
                }
            }
            // A cancel ends the seat's frame itself.
            EisRequest::TouchCancel(cancel) => {
                if let Some(finger) = device.fingers.remove(&cancel.touch_id) {
                    self.touch_cancelled(finger);
                    device.touched = !self.pending_touch_frame.is_empty();
                }
            }
            EisRequest::Frame(_) if std::mem::take(&mut device.touched) => self.touch_frame(),
            _ => {}
        }
    }

    pub(super) fn eis_release(&mut self, device: &mut Device) {
        let time = InputTime::now();
        for key in std::mem::take(&mut device.keys) {
            if let Some(keycode) = evdev_keycode(key) {
                self.key(keycode, KeyState::Released, time, KeyOrigin::Remote);
            }
        }
        for keysym in std::mem::take(&mut device.keysyms) {
            self.inject_keysym(Keysym::new(keysym), KeyAction::Release, KeyOrigin::Remote);
        }
        for button in std::mem::take(&mut device.buttons) {
            self.pointer_button(button, ButtonState::Released, time);
        }
        // Lifted fingers would tap; these never finished what they began.
        device.touched = false;
        let fingers: Vec<u32> = std::mem::take(&mut device.fingers).into_values().collect();
        self.touch_cancelled_many(&fingers);
    }

    pub(super) fn eis_release_devices(&mut self, connected: &mut Connected) {
        for mut device in std::mem::take(&mut connected.devices) {
            self.eis_release(&mut device);
        }
    }
}
