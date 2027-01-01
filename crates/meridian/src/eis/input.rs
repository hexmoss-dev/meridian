//! Translation of incoming EIS input events into compositor pointer,
//! keyboard, text, and touch events, with bounded per-device held state.

use std::collections::HashSet;

use reis::{eis, request::EisRequest};

use super::{Connected, Device, SessionId, Shared, Target};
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

fn is_stream_targets(stream_name: Option<&str>, targets: &[Target]) -> bool {
    let Some(stream_name) = stream_name else {
        return false;
    };
    !targets.is_empty()
        && targets.iter().all(|target| match &target.shared {
            Shared::Output(name) => name == stream_name,
            Shared::Toplevel(_) => false,
        })
}

fn request_numbers_finite(request: &EisRequest) -> bool {
    // A client can send anything, and the pointer stays wherever one such
    // number puts it.
    let numbers = match request {
        EisRequest::PointerMotion(motion) => [motion.dx, motion.dy],
        EisRequest::PointerMotionAbsolute(motion) => [motion.dx_absolute, motion.dy_absolute],
        EisRequest::ScrollDelta(scroll) => [scroll.dx, scroll.dy],
        EisRequest::TouchDown(down) => [down.x, down.y],
        EisRequest::TouchMotion(motion) => [motion.x, motion.y],
        _ => [0.0; 2],
    };
    numbers.iter().all(|number| number.is_finite())
}

struct HeldInput {
    keys: HashSet<u32>,
    keysyms: HashSet<u32>,
    buttons: HashSet<u32>,
    fingers: Vec<u32>,
}

impl HeldInput {
    fn take(device: &mut Device) -> Self {
        device.touched = false;
        Self {
            keys: std::mem::take(&mut device.keys),
            keysyms: std::mem::take(&mut device.keysyms),
            buttons: std::mem::take(&mut device.buttons),
            fingers: std::mem::take(&mut device.fingers).into_values().collect(),
        }
    }
}

impl State {
    fn active_stream_display_name(&self) -> Option<String> {
        self.runtime
            .stream_session
            .as_ref()
            .and(self.shell.stream_display.as_ref())
            .map(crate::outputs::Output::name)
    }

    fn eis_allowed_while_locked(&self, session: SessionId) -> bool {
        let stream_name = self.active_stream_display_name();
        self.protocols
            .eis
            .sessions
            .get(&session)
            .is_some_and(|held| is_stream_targets(stream_name.as_deref(), &held.targets))
    }

    pub(super) fn eis_input(
        &mut self,
        session: SessionId,
        device: &mut Device,
        request: EisRequest,
    ) {
        if self.locked() && !self.eis_allowed_while_locked(session) {
            return;
        }
        if !request_numbers_finite(&request) {
            return;
        }
        let time = InputTime::now();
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
            EisRequest::PointerMotion(_)
            | EisRequest::PointerMotionAbsolute(_)
            | EisRequest::Button(_) => self.eis_pointer(session, device, request, time),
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

    fn eis_pointer(
        &mut self,
        session: SessionId,
        device: &mut Device,
        request: EisRequest,
        time: InputTime,
    ) {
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
                    let finger = self.protocols.eis.next_finger;
                    self.protocols.eis.next_finger = finger.wrapping_add(1);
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
                    device.touched = !self.touch.pending_touch_frame.is_empty();
                }
            }
            EisRequest::Frame(_) if std::mem::take(&mut device.touched) => self.touch_frame(),
            _ => {}
        }
    }

    fn release_held_input(&mut self, held: HeldInput) {
        let time = InputTime::now();
        for key in held.keys {
            if let Some(keycode) = evdev_keycode(key) {
                self.key(keycode, KeyState::Released, time, KeyOrigin::Remote);
            }
        }
        for keysym in held.keysyms {
            self.inject_keysym(Keysym::new(keysym), KeyAction::Release, KeyOrigin::Remote);
        }
        for button in held.buttons {
            self.pointer_button(button, ButtonState::Released, time);
        }
        // Lifted fingers would tap; these never finished what they began.
        self.touch_cancelled_many(&held.fingers);
    }

    pub(super) fn eis_release(&mut self, device: &mut Device) {
        let held = HeldInput::take(device);
        self.release_held_input(held);
    }

    pub(crate) fn eis_release_non_stream(&mut self) {
        let stream_name = self.active_stream_display_name();
        let held: Vec<HeldInput> = self
            .protocols
            .eis
            .sessions
            .values_mut()
            .filter(|session| !is_stream_targets(stream_name.as_deref(), &session.targets))
            .flat_map(|session| &mut session.connections)
            .flat_map(|connected| &mut connected.devices)
            .filter(|device| !device.holds_nothing() || device.touched)
            .map(HeldInput::take)
            .collect();
        for item in held {
            self.release_held_input(item);
        }
    }

    pub(super) fn eis_release_devices(&mut self, connected: &mut Connected) {
        for mut device in std::mem::take(&mut connected.devices) {
            self.eis_release(&mut device);
        }
    }
}
