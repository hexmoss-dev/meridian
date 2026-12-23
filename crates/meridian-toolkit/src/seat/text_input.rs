use std::sync::{Mutex, PoisonError};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ZwpTextInputV3},
};

use super::{Devices, Input, queue};
use crate::{
    display::Heard,
    entry::{Composed, Preedit, Secret},
};

pub(super) fn release_text_input(heard: &mut Heard, gone: &ZwpTextInputV3) {
    let on = gone.data::<Mutex<Composing>>().and_then(|composing| {
        let mut composing = composing.lock().unwrap_or_else(PoisonError::into_inner);
        composing.composed = Composed::default();
        composing.on.take()
    });
    if let Some(surface) = on {
        queue(heard, &surface, Input::Typing(None));
    }
    gone.destroy();
}

pub(crate) fn add_text_input(
    seat: &WlSeat,
    manager: &ZwpTextInputManagerV3,
    handle: &QueueHandle<Heard>,
) {
    let text_input = manager.get_text_input(seat, handle, Mutex::default());
    if let Some(devices) = seat.data::<Mutex<Devices>>() {
        devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .text_input = Some(text_input);
    }
}

/// A seat's text input: the surface it is on, the commits sent on it, what
/// an input method composed since it last said done, and whether the seat's
/// last press was a finger's.
#[derive(Debug, Default)]
pub(crate) struct Composing {
    on: Option<WlSurface>,
    commits: u32,
    composed: Composed,
    by_finger: bool,
}

pub(super) fn pressed_by(seat: &WlSeat, finger: bool) {
    let text_input = seat.data::<Mutex<Devices>>().and_then(|devices| {
        devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .text_input
            .clone()
    });
    if let Some(composing) = text_input
        .as_ref()
        .and_then(|text_input| text_input.data::<Mutex<Composing>>())
    {
        composing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_finger = finger;
    }
}

pub(crate) fn pressed_by_finger(text_input: &ZwpTextInputV3) -> bool {
    text_input
        .data::<Mutex<Composing>>()
        .is_some_and(|composing| {
            composing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .by_finger
        })
}

pub(crate) fn commit(text_input: &ZwpTextInputV3) {
    if let Some(composing) = text_input.data::<Mutex<Composing>>() {
        let mut composing = composing.lock().unwrap_or_else(PoisonError::into_inner);
        composing.commits = composing.commits.wrapping_add(1);
    }
    text_input.commit();
}

impl Dispatch<ZwpTextInputV3, Mutex<Composing>> for Heard {
    fn event(
        heard: &mut Self,
        text_input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        composing: &Mutex<Composing>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut composing = composing.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            zwp_text_input_v3::Event::Enter { surface } => {
                composing.on = Some(surface.clone());
                queue(heard, &surface, Input::Typing(Some(text_input.clone())));
            }
            zwp_text_input_v3::Event::Leave { surface } => {
                composing.on = None;
                composing.composed = Composed::default();
                queue(heard, &surface, Input::Typing(None));
            }
            zwp_text_input_v3::Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                // Either of them below 0 hides the caret.
                let caret = usize::try_from(cursor_begin)
                    .ok()
                    .zip(usize::try_from(cursor_end).ok())
                    .map(|(begin, end)| begin.min(end)..begin.max(end));
                composing.composed.preedit = text.map(|text| Preedit {
                    text: Secret::from(text),
                    caret,
                });
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                composing.composed.commit = text.map(Secret::from);
            }
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                composing.composed.delete = (before_length as usize, after_length as usize);
            }
            zwp_text_input_v3::Event::Done { serial } => {
                let composed = std::mem::take(&mut composing.composed);
                let current = serial == composing.commits;
                if let Some(surface) = composing.on.clone() {
                    queue(heard, &surface, Input::Composed { composed, current });
                }
            }
            _ => {}
        }
    }
}
