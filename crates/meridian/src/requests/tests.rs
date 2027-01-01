use std::{cell::RefCell, rc::Rc};

use calloop::channel;

use super::reply_from_channel;
use crate::{
    control::{Reply, Request, Response, Shot},
    handlers::tests::{headless_state, spawn_shm_window, turn_until},
    window::WindowId,
};

#[test]
fn window_alone_screenshot_replies_asynchronously_with_straight_rgba() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _client = spawn_shm_window(&mut state, (240, 160), None, 0x8040_2010);
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });

    let id = state.shell.windows[0].id;
    let received: Rc<RefCell<Option<Response>>> = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&received);
    state.handle_request(
        Request::Screenshot(Shot::WindowAlone(id)),
        Reply::new(move |response| *slot.borrow_mut() = Some(response)),
    );
    // Reply is deferred onto the off-thread un-premultiply channel instead of
    // completing synchronously inside `handle_request`.
    assert!(
        received.borrow().is_none(),
        "window screenshot must not complete synchronously on the main thread"
    );

    turn_until(&mut state, &mut event_loop, |_| received.borrow().is_some());
    let response = received.borrow_mut().take().expect("screenshot response");
    let Response::Screenshot { image, frame } = response else {
        panic!("expected screenshot response, got {response:?}");
    };
    let [fx, fy, fw, fh] = frame.expect("window frame");
    assert!(fw >= 240 && fh >= 160);
    let cx = (fx + fw / 2).cast_unsigned();
    let cy = (fy + fh / 2).cast_unsigned();
    let idx = ((cy * image.width + cx) * 4) as usize;
    let pixel = &image.pixels[idx..idx + 4];
    // Premultiplied 0x80 (128/255) of (0x40, 0x20, 0x10) un-premultiplies to ~(127, 63, 31, 128).
    assert!(
        pixel[0].abs_diff(127) <= 2
            && pixel[1].abs_diff(63) <= 2
            && pixel[2].abs_diff(31) <= 2
            && pixel[3] == 0x80,
        "expected un-premultiplied straight RGBA, got {pixel:?}"
    );
}

#[test]
fn window_screenshot_missing_and_dropped_worker_channel_reply_with_error() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);

    let missing: Rc<RefCell<Option<Response>>> = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&missing);
    state.handle_request(
        Request::Screenshot(Shot::WindowAlone(WindowId(9999))),
        Reply::new(move |response| *slot.borrow_mut() = Some(response)),
    );
    assert!(matches!(
        missing.borrow().as_ref(),
        Some(Response::Error { .. })
    ));

    let dropped: Rc<RefCell<Option<Response>>> = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&dropped);
    let (tx, rx) = channel::channel::<Response>();
    assert!(reply_from_channel(
        &state.loop_handle,
        rx,
        Reply::new(move |response| *slot.borrow_mut() = Some(response)),
    ));
    drop(tx);
    turn_until(&mut state, &mut event_loop, |_| dropped.borrow().is_some());
    assert!(matches!(
        dropped.borrow().as_ref(),
        Some(Response::Error { .. })
    ));
}
