//! The pointer, fingers and keys on the toolkit's surfaces, queued on the
//! surface they are on, or the one that has the keyboard, and what an input
//! method composes, on the one the seat's text input is on.

mod cursor;
mod keyboard;
mod pointer;
mod pointer_lock;
mod text_input;

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use rustix::time::{ClockId, clock_gettime};
#[cfg(test)]
use wayland_client::protocol::{wl_keyboard, wl_pointer};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    protocol::{
        wl_keyboard::WlKeyboard,
        wl_pointer::WlPointer,
        wl_seat::{self, Capability, WlSeat},
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
};
use wayland_protocols::wp::{
    input_timestamps::zv1::client::zwp_input_timestamps_v1::{self, ZwpInputTimestampsV1},
    text_input::zv3::client::zwp_text_input_v3::ZwpTextInputV3,
};
#[cfg(test)]
use xkbcommon::xkb;

use self::keyboard::release_keyboard;
pub(crate) use self::keyboard::{Keys, Repeating, repeat};
#[cfg(test)]
use self::keyboard::{compose_locale_from, latin_keysym_of};
use self::pointer::release_pointer;
pub(crate) use self::pointer::{Pointing, show_cursor};
pub(crate) use self::pointer_lock::PointerLock;
pub(crate) use self::text_input::{add_text_input, commit, pressed_by_finger};
use self::text_input::{pressed_by, release_text_input};
use crate::{
    display::Heard,
    entry::{Composed, Secret},
    surface::{self, Shared},
    view::{
        Carry, Finger, Keystroke, Modifiers, PointerButton, RelativePointerEvent, ScrollSource,
    },
};

pub(crate) const VERSIONS: std::ops::RangeInclusive<u32> = 3..=8;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Input {
    Moved {
        by: Finger,
        x: f32,
        y: f32,
    },
    Left,
    RelativePointer(RelativePointerEvent),
    PointerLock(bool),
    Down {
        by: Finger,
        x: f32,
        y: f32,
        keys: Modifiers,
    },
    Up {
        by: Finger,
    },
    Secondary {
        x: f32,
        y: f32,
    },
    SecondaryUp {
        x: f32,
        y: f32,
    },
    Middle {
        x: f32,
        y: f32,
    },
    MiddleUp {
        x: f32,
        y: f32,
    },
    ExtraButton {
        button: PointerButton,
        pressed: bool,
        x: f32,
        y: f32,
    },
    Modifiers(Modifiers),
    Cancelled,
    Scroll {
        dx: f32,
        dy: f32,
        notches: bool,
        keys: Modifiers,
        source: ScrollSource,
    },
    ScrollEnded,
    Pinched {
        scale: f32,
    },
    PinchEnded,
    Focused(bool),
    Key(Keystroke),
    Typing(Option<ZwpTextInputV3>),
    Composed {
        composed: Composed,
        current: bool,
    },
    Pasted(Secret),
    DragData(Carry),
}

pub(crate) fn queue(heard: &mut Heard, surface: &WlSurface, input: Input) {
    queue_at(heard, surface, input, Instant::now());
}

fn queue_at(heard: &mut Heard, surface: &WlSurface, input: Input, at: Instant) {
    if let Some(told) = surface.data::<Shared>() {
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(
            input,
            Input::Moved {
                by: Finger::Pointer,
                ..
            }
        ) && let Some(last) = told.input.last_mut()
            && matches!(
                last.0,
                Input::Moved {
                    by: Finger::Pointer,
                    ..
                }
            )
        {
            *last = (input, at);
        } else {
            told.input.push((input, at));
        }
        heard.changed = true;
    }
}

/// When an event the compositor stamped `time` happened, or `stamped`
/// to the nanosecond where input-timestamps told it: on the monotonic
/// clock, as compositors keep it. Events are only timed against each
/// other, so a compositor on another clock still has them the right time
/// apart.
fn happened(time: u32, stamped: Option<Duration>) -> Instant {
    let read = Instant::now();
    let now = clock_gettime(ClockId::Monotonic);
    if let Some(stamped) = stamped {
        let now = Duration::new(
            now.tv_sec.cast_unsigned(),
            now.tv_nsec.cast_unsigned() as u32,
        );
        return read
            .checked_sub(now.saturating_sub(stamped))
            .unwrap_or(read);
    }
    let millis = now.tv_sec.cast_unsigned() * 1000 + now.tv_nsec.cast_unsigned() / 1_000_000;
    let Some(whole) = elapsed_millis(millis as u32, time) else {
        return read;
    };
    // From the start of the millisecond it was stamped in.
    let ago = Duration::from_millis(whole.into())
        + Duration::from_nanos(now.tv_nsec.cast_unsigned() % 1_000_000);
    read.checked_sub(ago).unwrap_or(read)
}

fn elapsed_millis(now_ms: u32, stamped_ms: u32) -> Option<u32> {
    let delta = now_ms.wrapping_sub(stamped_ms).cast_signed();
    (delta >= 0).then(|| delta.cast_unsigned())
}

#[derive(Debug, Default)]
pub(crate) struct Devices {
    global: Option<u32>,
    pointer: Option<WlPointer>,
    touch: Option<WlTouch>,
    keyboard: Option<WlKeyboard>,
    text_input: Option<ZwpTextInputV3>,
}

impl Devices {
    pub(crate) fn for_global(global: u32) -> Self {
        Self {
            global: Some(global),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn touch(&self) -> Option<WlTouch> {
        self.touch.clone()
    }
}

pub(crate) fn global_name(seat: &WlSeat) -> Option<u32> {
    seat.data::<Mutex<Devices>>()?
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .global
}

fn cancel_touches(heard: &mut Heard, surfaces: &mut HashMap<i32, WlSurface>) {
    let mut canceled: Vec<WlSurface> = Vec::new();
    for (_, surface) in surfaces.drain() {
        if !canceled.iter().any(|seen| seen.id() == surface.id()) {
            queue(heard, &surface, Input::Cancelled);
            canceled.push(surface);
        }
    }
}

fn release_touch(heard: &mut Heard, gone: &WlTouch) {
    if let Some(touching) = gone.data::<Mutex<Touching>>() {
        let mut touching = touching.lock().unwrap_or_else(PoisonError::into_inner);
        let seat_id = touching.seat.id();
        heard
            .touch_serials
            .retain(|_, (touch_seat, _)| touch_seat.id() != seat_id);
        cancel_touches(heard, &mut touching.surfaces);
        touching.stamps.destroy();
    }
    gone.release();
}

pub(crate) fn release_seat(heard: &mut Heard, seat: &WlSeat) {
    let seat_id = seat.id();
    let had_pointer = !heard.pointers.is_empty();
    if heard.pointers.remove(&seat_id) && had_pointer && heard.pointers.is_empty() {
        heard.changed = true;
    }
    let had_touchscreen = !heard.touchscreens.is_empty();
    if heard.touchscreens.remove(&seat_id) && had_touchscreen && heard.touchscreens.is_empty() {
        heard.touchscreen_changed = true;
    }
    if heard
        .pressed
        .as_ref()
        .is_some_and(|(pressed_seat, _)| pressed_seat.id() == seat_id)
    {
        heard.pressed = None;
    }
    if heard
        .pointer_pressed
        .as_ref()
        .is_some_and(|(pressed_seat, _)| pressed_seat.id() == seat_id)
    {
        heard.pointer_pressed = None;
    }
    heard
        .touch_serials
        .retain(|_, (touch_seat, _)| touch_seat.id() != seat_id);
    if heard
        .grab_serial
        .as_ref()
        .is_some_and(|(grab_seat, _)| grab_seat.id() == seat_id)
    {
        heard.grab_serial = None;
    }
    let taken = seat.data::<Mutex<Devices>>().map(|devices| {
        let mut devices = devices.lock().unwrap_or_else(PoisonError::into_inner);
        (
            devices.pointer.take(),
            devices.touch.take(),
            devices.keyboard.take(),
            devices.text_input.take(),
        )
    });
    if let Some((pointer, touch, keyboard, text_input)) = taken {
        if let Some(gone) = pointer {
            release_pointer(heard, &gone);
        }
        if let Some(gone) = touch {
            release_touch(heard, &gone);
        }
        if let Some(gone) = keyboard {
            release_keyboard(heard, &gone);
        }
        if let Some(gone) = text_input {
            release_text_input(heard, &gone);
        }
    }
    if seat.version() >= 5 {
        seat.release();
    }
}

impl Dispatch<WlSeat, Mutex<Devices>> for Heard {
    fn event(
        heard: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        devices: &Mutex<Devices>,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        else {
            return;
        };
        let mut devices = devices.lock().unwrap_or_else(PoisonError::into_inner);
        let pointer = capabilities.contains(Capability::Pointer);
        let had_pointer = !heard.pointers.is_empty();
        if pointer {
            heard.pointers.insert(seat.id());
        } else {
            heard.pointers.remove(&seat.id());
        }
        if had_pointer == heard.pointers.is_empty() {
            heard.changed = true;
        }
        if pointer && devices.pointer.is_none() {
            let pointing = Pointing::for_seat(seat.clone());
            let made = seat.get_pointer(handle, Mutex::new(pointing));
            if let Some(pointing) = made.data::<Mutex<Pointing>>() {
                let mut pointing = pointing.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(shapes) = &heard.cursor_shapes {
                    pointing.shape = Some(shapes.get_pointer(&made, handle, ()));
                }
                if let Some(manager) = &heard.input_timestamps {
                    pointing
                        .stamps
                        .ask(|told| manager.get_pointer_timestamps(&made, handle, told));
                }
                if let Some(gestures) = &heard.pointer_gestures {
                    pointing.pinch =
                        Some(gestures.get_pinch_gesture(&made, handle, Mutex::default()));
                }
            }
            devices.pointer = Some(made);
        } else if !pointer && let Some(gone) = devices.pointer.take() {
            release_pointer(heard, &gone);
        }
        let touch = capabilities.contains(Capability::Touch);
        let had = !heard.touchscreens.is_empty();
        if touch {
            heard.touchscreens.insert(seat.id());
        } else {
            heard.touchscreens.remove(&seat.id());
        }
        if had == heard.touchscreens.is_empty() {
            heard.touchscreen_changed = true;
        }
        if touch && devices.touch.is_none() {
            let touching = Touching {
                seat: seat.clone(),
                surfaces: HashMap::new(),
                stamps: Stamps::default(),
            };
            let made = seat.get_touch(handle, Mutex::new(touching));
            if let (Some(manager), Some(touching)) =
                (&heard.input_timestamps, made.data::<Mutex<Touching>>())
            {
                touching
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .stamps
                    .ask(|told| manager.get_touch_timestamps(&made, handle, told));
            }
            devices.touch = Some(made);
        } else if !touch && let Some(gone) = devices.touch.take() {
            release_touch(heard, &gone);
        }
        let keyboard = capabilities.contains(Capability::Keyboard);
        if keyboard && devices.keyboard.is_none() {
            devices.keyboard = Some(seat.get_keyboard(handle, ()));
        } else if !keyboard && let Some(gone) = devices.keyboard.take() {
            release_keyboard(heard, &gone);
        }
    }
}

#[derive(Debug)]
pub(crate) struct Touching {
    seat: WlSeat,
    surfaces: HashMap<i32, WlSurface>,
    stamps: Stamps,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Stamps {
    object: Option<ZwpInputTimestampsV1>,
    told: std::sync::Arc<Mutex<Option<Duration>>>,
}

impl Stamps {
    fn ask(
        &mut self,
        ask: impl FnOnce(std::sync::Arc<Mutex<Option<Duration>>>) -> ZwpInputTimestampsV1,
    ) {
        self.object = Some(ask(std::sync::Arc::clone(&self.told)));
    }

    fn take(&self) -> Option<Duration> {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn destroy(&mut self) {
        if let Some(object) = self.object.take() {
            object.destroy();
        }
    }
}

impl Dispatch<ZwpInputTimestampsV1, std::sync::Arc<Mutex<Option<Duration>>>> for Heard {
    fn event(
        _: &mut Self,
        _: &ZwpInputTimestampsV1,
        event: zwp_input_timestamps_v1::Event,
        told: &std::sync::Arc<Mutex<Option<Duration>>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zwp_input_timestamps_v1::Event::Timestamp {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
        } = event
        else {
            return;
        };
        let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
        *told.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(Duration::new(seconds, tv_nsec));
    }
}

impl Dispatch<WlTouch, Mutex<Touching>> for Heard {
    fn event(
        heard: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        touching: &Mutex<Touching>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut touching = touching.lock().unwrap_or_else(PoisonError::into_inner);
        let Touching {
            seat,
            surfaces,
            stamps,
        } = &mut *touching;
        match event {
            wl_touch::Event::Down {
                serial,
                time,
                surface,
                id,
                x,
                y,
            } => {
                heard.pressed = Some((seat.clone(), serial));
                heard.grab_serial = Some((seat.clone(), serial));
                pressed_by(seat, true);
                let at = happened(time, stamps.take());
                // Its moves and lift go nowhere either, its surface unknown.
                if surface::close_menus_beside(heard, &surface) {
                    return;
                }
                heard.touch_serials.insert(id, (seat.clone(), serial));
                let by = Finger::Touch(id);
                let (x, y) = (x as f32, y as f32);
                let keys = heard.keys.modifiers();
                queue_at(heard, &surface, Input::Down { by, x, y, keys }, at);
                surfaces.insert(id, surface);
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                let stamped = stamps.take();
                if let Some(surface) = surfaces.get(&id) {
                    let by = Finger::Touch(id);
                    let (x, y) = (x as f32, y as f32);
                    let at = happened(time, stamped);
                    queue_at(heard, surface, Input::Moved { by, x, y }, at);
                }
            }
            wl_touch::Event::Up { time, id, .. } => {
                heard.touch_serials.remove(&id);
                let stamped = stamps.take();
                if let Some(surface) = surfaces.remove(&id) {
                    let by = Finger::Touch(id);
                    queue_at(heard, &surface, Input::Up { by }, happened(time, stamped));
                }
            }
            wl_touch::Event::Cancel => {
                let seat_id = seat.id();
                heard
                    .touch_serials
                    .retain(|_, (touch_seat, _)| touch_seat.id() != seat_id);
                cancel_touches(heard, surfaces);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
