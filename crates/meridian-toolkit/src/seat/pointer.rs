use std::{
    sync::{Mutex, PoisonError, Weak},
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    protocol::{
        wl_compositor::WlCompositor,
        wl_pointer::{self, ButtonState, WlPointer},
        wl_seat::WlSeat,
        wl_shm::WlShm,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    pointer_gestures::zv1::client::zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
};

use super::{
    Devices, Input, Stamps,
    cursor::BitmapCursorSurface,
    happened,
    pointer_lock::{LockInner, release_locks_for_pointer},
    queue, queue_at,
    text_input::pressed_by,
};
use crate::{
    display::Heard,
    surface::{self, Shared},
    view::{Cursor, Finger, Modifiers, PointerButton, ScrollSource},
};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_SIDE: u32 = 0x113;
const BTN_EXTRA: u32 = 0x114;

pub(super) fn release_pointer(heard: &mut Heard, gone: &WlPointer) {
    let (over, mut locks) = gone
        .data::<Mutex<Pointing>>()
        .map(|pointing| {
            let mut pointing = pointing.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(shape) = pointing.shape.take() {
                shape.destroy();
            }
            if let Some(pinch) = pointing.pinch.take() {
                pinch.destroy();
            }
            pointing.stamps.destroy();
            pointing.bitmap_cursor = None;
            pointing.clear_transient();
            pointing.shown = None;
            let locks = std::mem::take(&mut pointing.locks);
            (pointing.over.take(), locks)
        })
        .unwrap_or_default();
    release_locks_for_pointer(heard, &mut locks);
    if let Some(surface) = over {
        queue(heard, &surface, Input::Left);
    }
    gone.release();
}

#[derive(Debug, Default)]
pub(crate) struct Pointing {
    pub(super) seat: Option<WlSeat>,
    over: Option<WlSurface>,
    at: (f32, f32),
    scrolled: (f32, f32),
    notched: (i32, i32),
    scroll_source: ScrollSource,
    stopped: bool,
    time: Option<(u32, Option<Duration>)>,
    pub(super) stamps: Stamps,
    pub(super) shape: Option<WpCursorShapeDeviceV1>,
    entered: u32,
    shown: Option<Cursor>,
    bitmap_cursor: Option<BitmapCursorSurface>,
    closing: Vec<u32>,
    pub(super) pinch: Option<ZwpPointerGesturePinchV1>,
    pub(super) locks: Vec<Weak<Mutex<LockInner>>>,
}

impl Pointing {
    pub(super) fn for_seat(seat: WlSeat) -> Self {
        Self {
            seat: Some(seat),
            ..Self::default()
        }
    }

    pub(super) fn is_over(&self, surface: &WlSurface) -> bool {
        self.over
            .as_ref()
            .is_some_and(|over| over.id() == surface.id())
    }

    fn clear_transient(&mut self) {
        self.closing.clear();
        self.scrolled = (0.0, 0.0);
        self.notched = (0, 0);
        self.scroll_source = ScrollSource::default();
        self.stopped = false;
        self.time = None;
    }

    fn take_scroll(&mut self, keys: Modifiers) -> Option<Input> {
        let (scrolled, notched, source) = (
            std::mem::take(&mut self.scrolled),
            std::mem::take(&mut self.notched),
            std::mem::take(&mut self.scroll_source),
        );
        if notched != (0, 0) {
            let turned = |by: i32| by as f32 / 120.0;
            return Some(Input::Scroll {
                dx: turned(notched.0),
                dy: turned(notched.1),
                notches: true,
                keys,
                source,
            });
        }
        (scrolled != (0.0, 0.0)).then_some(Input::Scroll {
            dx: scrolled.0,
            dy: scrolled.1,
            notches: false,
            keys,
            source,
        })
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, Mutex<Option<WlSurface>>> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        on: &Mutex<Option<WlSurface>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut on = on.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            zwp_pointer_gesture_pinch_v1::Event::Begin { surface, .. } => *on = Some(surface),
            zwp_pointer_gesture_pinch_v1::Event::Update { scale, .. } => {
                if let Some(surface) = on.as_ref() {
                    let scale = scale as f32;
                    queue(heard, surface, Input::Pinched { scale });
                }
            }
            zwp_pointer_gesture_pinch_v1::Event::End { .. } => {
                if let Some(surface) = on.take() {
                    queue(heard, &surface, Input::PinchEnded);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, Mutex<Pointing>> for Heard {
    fn event(
        heard: &mut Self,
        pointer: &WlPointer,
        event: wl_pointer::Event,
        pointing: &Mutex<Pointing>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut pointing = pointing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut at = None;
        let input = match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                pointing.over = Some(surface);
                pointing.entered = serial;
                pointing.shown = None;
                pointing.at = (surface_x as f32, surface_y as f32);
                moved(&pointing)
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                at = Some(happened(time, pointing.stamps.take()));
                pointing.at = (surface_x as f32, surface_y as f32);
                moved(&pointing)
            }
            wl_pointer::Event::Leave { surface, .. } => {
                pointing.over = None;
                pointing.clear_transient();
                queue(heard, &surface, Input::Left);
                return;
            }
            wl_pointer::Event::Axis {
                time,
                axis: WEnum::Value(axis),
                value,
            } => match pointer_axis(heard, pointer, &mut pointing, time, axis, value) {
                Some((when, input)) => {
                    at = when;
                    input
                }
                None => return,
            },
            wl_pointer::Event::AxisValue120 {
                axis: WEnum::Value(axis),
                value120,
            } => {
                match axis {
                    wl_pointer::Axis::HorizontalScroll => pointing.notched.0 += value120,
                    wl_pointer::Axis::VerticalScroll => pointing.notched.1 += value120,
                    _ => {}
                }
                return;
            }
            wl_pointer::Event::AxisSource {
                axis_source: WEnum::Value(source),
            } => {
                pointing.scroll_source = match source {
                    wl_pointer::AxisSource::Finger => ScrollSource::Finger,
                    wl_pointer::AxisSource::Continuous => ScrollSource::Continuous,
                    wl_pointer::AxisSource::WheelTilt => ScrollSource::WheelTilt,
                    _ => ScrollSource::Wheel,
                };
                return;
            }
            wl_pointer::Event::AxisStop { time, .. } => {
                pointing.time = Some((time, pointing.stamps.take()));
                pointing.stopped = true;
                return;
            }
            wl_pointer::Event::Frame => {
                framed(heard, &mut pointing);
                return;
            }
            wl_pointer::Event::Button {
                serial,
                time,
                button,
                state: WEnum::Value(state),
            } => match pointer_button(heard, &mut pointing, serial, time, button, state) {
                Some((when, input)) => {
                    at = Some(when);
                    input
                }
                None => return,
            },
            _ => return,
        };
        if let Some(surface) = &pointing.over {
            queue_at(heard, surface, input, at.unwrap_or_else(Instant::now));
        }
    }
}

fn pointer_axis(
    heard: &Heard,
    pointer: &WlPointer,
    pointing: &mut Pointing,
    time: u32,
    axis: wl_pointer::Axis,
    value: f64,
) -> Option<(Option<Instant>, Input)> {
    pointing.time = Some((time, pointing.stamps.take()));
    match axis {
        wl_pointer::Axis::HorizontalScroll => pointing.scrolled.0 += value as f32,
        wl_pointer::Axis::VerticalScroll => pointing.scrolled.1 += value as f32,
        _ => {}
    }
    // Before frames, each event is one.
    if pointer.version() >= 5 {
        return None;
    }
    let when = pointing
        .time
        .take()
        .map(|(time, stamped)| happened(time, stamped));
    let input = pointing.take_scroll(heard.keys.modifiers())?;
    Some((when, input))
}

fn pointer_button(
    heard: &mut Heard,
    pointing: &mut Pointing,
    serial: u32,
    time: u32,
    button: u32,
    state: ButtonState,
) -> Option<(Instant, Input)> {
    let when = happened(time, pointing.stamps.take());
    if state == ButtonState::Pressed
        && let Some(seat) = &pointing.seat
    {
        heard.pressed = Some((seat.clone(), serial));
        heard.pointer_pressed = Some((seat.clone(), serial));
        heard.grab_serial = Some((seat.clone(), serial));
        pressed_by(seat, false);
    }
    if closes_menus(heard, pointing, button, state) {
        return None;
    }
    let input = pressed(button, state, pointing.at, heard.keys.modifiers())?;
    Some((when, input))
}

pub(crate) fn show_cursor(
    seat: &WlSeat,
    compositor: &WlCompositor,
    shm: Option<&WlShm>,
    handle: &QueueHandle<Heard>,
) {
    let Some(pointer) = seat.data::<Mutex<Devices>>().and_then(|devices| {
        devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pointer
            .clone()
    }) else {
        return;
    };
    let Some(pointing) = pointer.data::<Mutex<Pointing>>() else {
        return;
    };
    let mut pointing = pointing.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(over) = &pointing.over else {
        return;
    };
    // Only the toolkit's own surfaces.
    let Some(told) = over.data::<Shared>() else {
        return;
    };
    let wanted = told
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .cursor
        .clone()
        .unwrap_or_default();
    if pointing.shown.as_ref() == Some(&wanted) {
        return;
    }
    let serial = pointing.entered;
    match &wanted {
        Cursor::Hidden => pointer.set_cursor(serial, None, 0, 0),
        Cursor::Bitmap(bitmap) => {
            let Some(shm) = shm else {
                tracing::warn!("cannot show custom bitmap cursor without wl_shm");
                return;
            };
            let surface = pointing
                .bitmap_cursor
                .get_or_insert_with(|| BitmapCursorSurface::new(compositor, handle));
            if !surface.present(&pointer, serial, bitmap, shm, handle) {
                return;
            }
        }
        named => match (shape_of(named), &pointing.shape) {
            (Some(shape_id), Some(shape)) => shape.set_shape(serial, shape_id),
            _ => return,
        },
    }
    pointing.shown = Some(wanted);
}

fn shape_of(cursor: &Cursor) -> Option<Shape> {
    Some(match cursor {
        Cursor::Default => Shape::Default,
        Cursor::Pointer => Shape::Pointer,
        Cursor::Text => Shape::Text,
        Cursor::Crosshair => Shape::Crosshair,
        Cursor::Move => Shape::Move,
        Cursor::Grab => Shape::Grab,
        Cursor::Grabbing => Shape::Grabbing,
        Cursor::NotAllowed => Shape::NotAllowed,
        Cursor::NorthResize => Shape::NResize,
        Cursor::NorthEastResize => Shape::NeResize,
        Cursor::EastResize => Shape::EResize,
        Cursor::SouthEastResize => Shape::SeResize,
        Cursor::SouthResize => Shape::SResize,
        Cursor::SouthWestResize => Shape::SwResize,
        Cursor::WestResize => Shape::WResize,
        Cursor::NorthWestResize => Shape::NwResize,
        Cursor::ColumnResize => Shape::ColResize,
        Cursor::RowResize => Shape::RowResize,
        Cursor::AllScroll => Shape::AllScroll,
        Cursor::Hidden | Cursor::Bitmap(_) => return None,
    })
}

fn pressed(button: u32, state: ButtonState, (x, y): (f32, f32), keys: Modifiers) -> Option<Input> {
    let by = Finger::Pointer;
    Some(match (state, button) {
        (ButtonState::Pressed, BTN_LEFT) => Input::Down { by, x, y, keys },
        (ButtonState::Pressed, BTN_RIGHT) => Input::Secondary { x, y },
        (ButtonState::Pressed, BTN_MIDDLE) => Input::Middle { x, y },
        (ButtonState::Pressed, BTN_SIDE) => Input::ExtraButton {
            button: PointerButton::Back,
            pressed: true,
            x,
            y,
        },
        (ButtonState::Pressed, BTN_EXTRA) => Input::ExtraButton {
            button: PointerButton::Forward,
            pressed: true,
            x,
            y,
        },
        (ButtonState::Pressed, code) => Input::ExtraButton {
            button: PointerButton::Extra(code),
            pressed: true,
            x,
            y,
        },
        (ButtonState::Released, BTN_LEFT) => Input::Up { by },
        (ButtonState::Released, BTN_RIGHT) => Input::SecondaryUp { x, y },
        (ButtonState::Released, BTN_MIDDLE) => Input::MiddleUp { x, y },
        (ButtonState::Released, BTN_SIDE) => Input::ExtraButton {
            button: PointerButton::Back,
            pressed: false,
            x,
            y,
        },
        (ButtonState::Released, BTN_EXTRA) => Input::ExtraButton {
            button: PointerButton::Forward,
            pressed: false,
            x,
            y,
        },
        (ButtonState::Released, code) => Input::ExtraButton {
            button: PointerButton::Extra(code),
            pressed: false,
            x,
            y,
        },
        _ => return None,
    })
}

fn closes_menus(
    heard: &mut Heard,
    pointing: &mut Pointing,
    button: u32,
    state: ButtonState,
) -> bool {
    if state == ButtonState::Released {
        let Some(closing) = pointing.closing.iter().position(|&held| held == button) else {
            return false;
        };
        pointing.closing.swap_remove(closing);
        return true;
    }
    let closed = pointing
        .over
        .as_ref()
        .is_some_and(|surface| surface::close_menus_beside(heard, surface));
    if closed {
        pointing.closing.push(button);
    }
    closed
}

fn framed(heard: &mut Heard, pointing: &mut Pointing) {
    let scrolled = pointing.take_scroll(heard.keys.modifiers());
    let stopped = std::mem::take(&mut pointing.stopped);
    let at = pointing
        .time
        .take()
        .map_or_else(Instant::now, |(time, stamped)| happened(time, stamped));
    if let Some(surface) = &pointing.over {
        for input in scrolled
            .into_iter()
            .chain(stopped.then_some(Input::ScrollEnded))
        {
            queue_at(heard, surface, input, at);
        }
    }
}

fn moved(pointing: &Pointing) -> Input {
    Input::Moved {
        by: Finger::Pointer,
        x: pointing.at.0,
        y: pointing.at.1,
    }
}
