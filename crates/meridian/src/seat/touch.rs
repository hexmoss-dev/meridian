//! Touch: each finger on the surface it came down on, wherever it goes,
//! until it is lifted, and the drag a finger holds.

use wayland_server::{
    Client, DataInit, DisplayHandle, Resource,
    backend::ClientId,
    protocol::{
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
};

use super::{events::InputTime, serials, timestamps::Stamps};
use crate::{
    dispatch::Requests,
    geometry::{Logical, Point},
    grabs::FingerGrab,
    render::SurfaceHit,
    selection::drag::DragGrab,
    serial::Serial,
    state::State,
    window::WindowId,
};

/// A finger down on a surface: a client may begin a drag or window move/resize
/// with its serial while the slot stays held.
#[derive(Debug, Clone)]
pub struct TouchPress {
    pub serial: Serial,
    pub slot: u32,
    pub focus: SurfaceHit,
    pub location: Point<f64, Logical>,
}

#[derive(Default)]
pub struct Touch {
    resources: Vec<WlTouch>,
    fingers: Vec<(u32, SurfaceHit)>,
    presses: Vec<TouchPress>,
    last_down: Option<(Serial, WlSurface)>,
    grab: Option<DragGrab>,
    window: Option<(u32, FingerGrab)>,
    /// The surfaces told of fingers since the last frame.
    unframed: Vec<WlSurface>,
}

impl Touch {
    /// The press `serial` was sent with, while that finger slot is still down.
    pub fn held_press(&self, serial: Serial) -> Option<&TouchPress> {
        self.presses.iter().find(|press| press.serial == serial)
    }

    pub fn press(&self) -> Option<&TouchPress> {
        self.presses.last()
    }

    pub fn last_down(&self) -> Option<&(Serial, WlSurface)> {
        self.last_down.as_ref()
    }

    pub fn grab(&self) -> Option<&DragGrab> {
        self.grab.as_ref()
    }

    pub fn has_fingers(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// Whether a finger is currently down on `surface`.
    pub fn has_finger_on(&self, surface: &WlSurface) -> bool {
        self.fingers.iter().any(|(_, (held, _))| held == surface)
    }

    /// Whether a finger moves or resizes a window.
    pub fn holds_window(&self) -> bool {
        self.window.is_some()
    }

    /// The slot moving or resizing a window, if one is.
    pub fn window_slot(&self) -> Option<u32> {
        self.window.as_ref().map(|&(slot, _)| slot)
    }

    /// The window a finger moves, if one does.
    pub fn moved_window(&self) -> Option<WindowId> {
        match &self.window {
            Some((_, FingerGrab::Move(grab))) => Some(grab.window),
            _ => None,
        }
    }

    /// Whether the client of `surface` hears touch at all.
    pub fn heard_by(&self, surface: &WlSurface) -> bool {
        self.touches_of(surface).next().is_some()
    }

    fn touches_of<'a>(&'a self, surface: &'a WlSurface) -> impl Iterator<Item = &'a WlTouch> {
        self.resources
            .iter()
            .filter(move |touch| touch.id().same_client_as(&surface.id()))
    }

    fn unframed(&mut self, surface: &WlSurface) {
        if !self
            .unframed
            .iter()
            .any(|told| told.id().same_client_as(&surface.id()))
        {
            self.unframed.push(surface.clone());
        }
    }
}

impl State {
    pub(crate) fn touch_down_on(
        &mut self,
        slot: u32,
        hit: SurfaceHit,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        if self.seat.touch.grab.is_some() {
            return;
        }
        let serial = Serial::next();
        let (surface, origin) = &hit;
        let at = (location - *origin).upscale(crate::compositor::client_scale_of(surface));
        let touch = &mut self.seat.touch;
        for wl_touch in touch.touches_of(surface) {
            stamp(wl_touch, time);
            wl_touch.down(
                serial.into(),
                time.millis(),
                surface,
                slot.cast_signed(),
                at.x,
                at.y,
            );
        }
        serials::note(surface, serial);
        touch.unframed(surface);
        touch.last_down = Some((serial, surface.clone()));
        touch.presses.retain(|press| press.slot != slot);
        touch.presses.push(TouchPress {
            serial,
            slot,
            focus: hit.clone(),
            location,
        });
        touch.fingers.retain(|&(held, _)| held != slot);
        let surface = hit.0.clone();
        touch.fingers.push((slot, hit));
        self.text_input_pressed(&surface);
    }

    pub(crate) fn touch_motion_of(
        &mut self,
        slot: u32,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        if let Some((held, mut grab)) = self.seat.touch.window.take() {
            if held == slot {
                match &mut grab {
                    FingerGrab::Move(grab) => self.drag_window(grab, location),
                    FingerGrab::Resize(grab) => self.resize_held(grab, location),
                }
            }
            // Ended meanwhile if another took its place.
            if self.seat.touch.window.is_none() {
                self.seat.touch.window = Some((held, grab));
            } else {
                self.let_go_of_window(grab);
            }
            if held == slot {
                return;
            }
        }
        if let Some(grab) = self
            .seat
            .touch
            .grab
            .as_ref()
            .filter(|grab| grab.finger == Some(slot))
        {
            let session = grab.session;
            if let Some(keep) = grab.keep.clone() {
                self.send_touch_motion(slot, &keep, location, time);
            }
            let under = self.surface_under(location);
            self.drag_motion(session, under, location, time.millis());
            return;
        }
        let Some((_, hit)) = self
            .seat
            .touch
            .fingers
            .iter()
            .find(|&&(held, _)| held == slot)
            .cloned()
        else {
            return;
        };
        self.send_touch_motion(slot, &hit, location, time);
    }

    fn send_touch_motion(
        &mut self,
        slot: u32,
        (surface, origin): &SurfaceHit,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        let at = (location - *origin).upscale(crate::compositor::client_scale_of(surface));
        let touch = &mut self.seat.touch;
        for wl_touch in touch.touches_of(surface) {
            stamp(wl_touch, time);
            wl_touch.motion(time.millis(), slot.cast_signed(), at.x, at.y);
        }
        touch.unframed(surface);
    }

    pub(crate) fn touch_up_of(&mut self, slot: u32, time: InputTime) {
        if self
            .seat
            .touch
            .window
            .as_ref()
            .is_some_and(|&(held, _)| held == slot)
        {
            if let Some((_, grab)) = self.seat.touch.window.take() {
                self.let_go_of_window(grab);
            }
            self.seat.touch.presses.retain(|press| press.slot != slot);
            if self.seat.touch.fingers.is_empty() && self.seat.touch.grab.is_none() {
                self.seat.touch.presses.clear();
            }
            if self.seat.touch.fingers.is_empty() {
                self.hide_text_loupe();
            }
            return;
        }
        if self
            .seat
            .touch
            .grab
            .as_ref()
            .is_some_and(|grab| grab.finger == Some(slot))
        {
            let mut grab = self.seat.touch.grab.take().expect("the finger's drag");
            if let Some((surface, _)) = &grab.keep {
                self.send_touch_up(slot, surface, time);
            }
            grab.dropping = true;
            self.drag_let_go(grab.session, grab.dropping);
            self.seat.touch.presses.retain(|press| press.slot != slot);
            if self.seat.touch.fingers.is_empty() {
                self.seat.touch.presses.clear();
                self.hide_text_loupe();
            }
            return;
        }
        let touch = &mut self.seat.touch;
        let Some(at) = touch.fingers.iter().position(|&(held, _)| held == slot) else {
            return;
        };
        let (_, (surface, _)) = touch.fingers.remove(at);
        touch.presses.retain(|press| press.slot != slot);
        self.send_touch_up(slot, &surface, time);
        if self.seat.touch.fingers.is_empty() {
            self.hide_text_loupe();
        } else if !self.seat.touch.has_finger_on(&surface) {
            self.clear_text_loupe_for(&surface);
        }
    }

    fn send_touch_up(&mut self, slot: u32, surface: &WlSurface, time: InputTime) {
        let serial = Serial::next();
        let touch = &mut self.seat.touch;
        for wl_touch in touch.touches_of(surface) {
            stamp(wl_touch, time);
            wl_touch.up(serial.into(), time.millis(), slot.cast_signed());
        }
        serials::note(surface, serial);
        touch.unframed(surface);
        if touch.fingers.is_empty() && touch.grab.is_none() {
            touch.presses.clear();
        }
    }

    pub(crate) fn touch_frame_end(&mut self) {
        let touch = &mut self.seat.touch;
        for surface in std::mem::take(&mut touch.unframed) {
            for wl_touch in touch.touches_of(&surface) {
                wl_touch.frame();
            }
        }
    }

    pub(crate) fn touch_cancel_all(&mut self) {
        let touch = &mut self.seat.touch;
        let mut told: Vec<WlSurface> = Vec::new();
        for (_, (surface, _)) in std::mem::take(&mut touch.fingers) {
            if told
                .iter()
                .any(|other| other.id().same_client_as(&surface.id()))
            {
                continue;
            }
            for wl_touch in touch.touches_of(&surface) {
                wl_touch.cancel();
            }
            told.push(surface);
        }
        if let Some((surface, _)) = touch.grab.as_ref().and_then(|grab| grab.keep.as_ref())
            && !told
                .iter()
                .any(|other| other.id().same_client_as(&surface.id()))
        {
            for wl_touch in touch.touches_of(surface) {
                wl_touch.cancel();
            }
        }
        touch.unframed.clear();
        touch.presses.clear();
        let window = touch.window.take();
        if let Some(grab) = touch.grab.take() {
            self.drag_let_go(grab.session, false);
        }
        if let Some((_, grab)) = window {
            self.let_go_of_window(grab);
        }
        self.hide_text_loupe();
    }

    pub(crate) fn hold_window_by_finger(&mut self, slot: u32, grab: FingerGrab) {
        self.take_finger_from_client(slot);
        if let Some((_, held)) = self.seat.touch.window.replace((slot, grab)) {
            self.let_go_of_window(held);
        }
        self.update_hot_corner(self.shell.pointer);
    }

    pub(crate) fn take_finger_from_client(&mut self, slot: u32) {
        let touch = &mut self.seat.touch;
        let client = touch
            .fingers
            .iter()
            .find(|&&(held, _)| held == slot)
            .map(|(_, (surface, _))| surface.clone());
        if let Some(surface) = client {
            for wl_touch in touch.touches_of(&surface) {
                wl_touch.cancel();
            }
            touch
                .fingers
                .retain(|(_, (other, _))| !other.id().same_client_as(&surface.id()));
            touch
                .presses
                .retain(|press| !press.focus.0.id().same_client_as(&surface.id()));
            touch
                .unframed
                .retain(|other| !other.id().same_client_as(&surface.id()));
        }
    }

    pub(crate) fn cancel_touch_client(&mut self, surface: &WlSurface, slots: &[u32]) {
        if self
            .seat
            .touch
            .window
            .as_ref()
            .is_some_and(|&(held, _)| slots.contains(&held))
            && let Some((_, grab)) = self.seat.touch.window.take()
        {
            self.let_go_of_window(grab);
        }
        let mut sent_cancel = false;
        let owns_grab = self.seat.touch.grab.as_ref().is_some_and(|grab| {
            grab.finger.is_some_and(|finger| slots.contains(&finger))
                || grab.origin().id().same_client_as(&surface.id())
                || grab
                    .keep
                    .as_ref()
                    .is_some_and(|(kept, _)| kept.id().same_client_as(&surface.id()))
        });
        if owns_grab && let Some(grab) = self.seat.touch.grab.take() {
            if let Some((kept, _)) = &grab.keep {
                for wl_touch in self.seat.touch.touches_of(kept) {
                    wl_touch.cancel();
                }
                sent_cancel = true;
            }
            self.drag_let_go(grab.session, false);
        }
        let touch = &mut self.seat.touch;
        let had_fingers = touch
            .fingers
            .iter()
            .any(|(_, (other, _))| other.id().same_client_as(&surface.id()));
        if had_fingers && !sent_cancel {
            for wl_touch in touch.touches_of(surface) {
                wl_touch.cancel();
            }
        }
        touch
            .fingers
            .retain(|(_, (other, _))| !other.id().same_client_as(&surface.id()));
        touch
            .presses
            .retain(|press| !press.focus.0.id().same_client_as(&surface.id()));
        touch
            .unframed
            .retain(|other| !other.id().same_client_as(&surface.id()));
        if touch.fingers.is_empty() && touch.window.is_none() {
            self.hide_text_loupe();
        }
    }

    fn let_go_of_window(&mut self, grab: FingerGrab) {
        match grab {
            FingerGrab::Move(grab) => {
                self.drop_window(grab.window, grab.origin);
                self.follow_display(grab.window);
            }
            FingerGrab::Resize(grab) => {
                let neighbours: Vec<_> = grab.neighbours.iter().map(|&(id, ..)| id).collect();
                self.end_resize(grab.window, &neighbours);
            }
        }
    }

    pub(crate) fn set_touch_grab(&mut self, grab: DragGrab) {
        if grab.keep.is_none()
            && let Some(slot) = grab.finger
        {
            self.take_finger_from_client(slot);
        }
        let touch = &mut self.seat.touch;
        touch.fingers.retain(|&(slot, _)| Some(slot) != grab.finger);
        touch
            .presses
            .retain(|press| Some(press.slot) != grab.finger);
        if let Some(held) = touch.grab.replace(grab) {
            self.drag_let_go(held.session, false);
        }
    }

    pub(crate) fn unset_touch_grab(&mut self) {
        if let Some(grab) = self.seat.touch.grab.take() {
            if let Some(slot) = grab.finger {
                self.seat.touch.presses.retain(|press| press.slot != slot);
            }
            if self.seat.touch.fingers.is_empty() {
                self.seat.touch.presses.clear();
            }
            self.drag_let_go(grab.session, false);
        }
    }

    pub(super) fn touch_bound(&mut self, wl_touch: WlTouch) {
        self.seat.touch.resources.push(wl_touch);
    }
}

fn stamp(wl_touch: &WlTouch, time: InputTime) {
    if let Some(data) = wl_touch.data::<TouchData>() {
        data.stamps.stamp(time);
    }
}

#[derive(Debug, Default)]
pub(super) struct TouchData {
    pub(super) stamps: Stamps,
}

impl Requests<WlTouch> for TouchData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WlTouch,
        _request: wl_touch::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &WlTouch) {
        state.seat.touch.resources.retain(|touch| touch != resource);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::net::UnixStream,
        time::{Duration, Instant},
    };

    use calloop::EventLoop;
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_seat::WlSeat,
            wl_surface::WlSurface as ClientSurface, wl_touch::WlTouch as ClientTouch,
        },
    };

    use super::*;
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        grabs::{FingerGrab, MoveGrab},
        selection::drag::DragGrab,
        touch::Finger,
        window::WindowId,
    };

    #[derive(Default)]
    struct TouchClient {
        frames: usize,
    }

    impl Dispatch<WlRegistry, GlobalListContents> for TouchClient {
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

    macro_rules! ignore_touch_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for TouchClient {
                    fn event(
                        _: &mut Self,
                        _: &$ty,
                        _: <$ty as wayland_client::Proxy>::Event,
                        (): &(),
                        _: &Connection,
                        _: &QueueHandle<Self>,
                    ) {}
                }
            )+
        };
    }

    ignore_touch_dispatch!(WlCompositor, ClientSurface, WlSeat);

    impl Dispatch<ClientTouch, ()> for TouchClient {
        fn event(
            client: &mut Self,
            _: &ClientTouch,
            event: wayland_client::protocol::wl_touch::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(event, wayland_client::protocol::wl_touch::Event::Frame) {
                client.frames += 1;
            }
        }
    }

    struct ClientHandle {
        surfaces: Vec<WlSurface>,
        done_tx: std::sync::mpsc::Sender<()>,
        handle: std::thread::JoinHandle<usize>,
    }

    fn attach_touch_client(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        surface_count: usize,
    ) -> ClientHandle {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        let before = state.seat.touch.resources.len();
        state.add_client(server_end);

        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("wayland connection");
            let (globals, mut queue) = registry_queue_init::<TouchClient>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
            let _touch = seat.get_touch(&qh, ());
            let surfaces: Vec<_> = (0..surface_count)
                .map(|_| {
                    let surf = compositor.create_surface(&qh, ());
                    surf.commit();
                    surf
                })
                .collect();
            let mut client = TouchClient::default();
            queue.roundtrip(&mut client).expect("roundtrip");
            let ids: Vec<_> = surfaces.iter().map(|s| s.id().protocol_id()).collect();
            ready_tx.send(ids).expect("ready");
            let _ = done_rx.recv();
            let _ = queue.roundtrip(&mut client);
            client.frames
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        let surface_ids = loop {
            if let Ok(ids) = ready_rx.try_recv() {
                break ids;
            }
            assert!(Instant::now() < deadline, "timed out waiting for client");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        };
        let client = state.seat.touch.resources[before].client().expect("client");
        let surfaces = surface_ids
            .into_iter()
            .map(|id| {
                client
                    .object_from_protocol_id::<WlSurface>(&state.display, id)
                    .expect("client surface")
            })
            .collect();
        ClientHandle {
            surfaces,
            done_tx,
            handle,
        }
    }

    fn state_with_touch_surface() -> (
        EventLoop<'static, State>,
        State,
        WlSurface,
        std::sync::mpsc::Sender<()>,
        std::thread::JoinHandle<usize>,
    ) {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        state.add_touchscreen();
        let mut client = attach_touch_client(&mut event_loop, &mut state, 1);
        let surface = client.surfaces.remove(0);
        (event_loop, state, surface, client.done_tx, client.handle)
    }

    fn finish_touch_client(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        done_tx: &std::sync::mpsc::Sender<()>,
        handle: std::thread::JoinHandle<usize>,
    ) -> usize {
        let _ = done_tx.send(());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !handle.is_finished() {
            assert!(Instant::now() < deadline, "timed out waiting for client");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
        handle.join().expect("client thread")
    }

    #[test]
    fn multi_touch_tracks_serial_per_slot_and_unset_touch_grab_clears_press() {
        let (mut event_loop, mut state, surface, done_tx, handle) = state_with_touch_surface();
        let hit: SurfaceHit = (surface.clone(), (0.0, 0.0).into());
        let now = InputTime::now();

        state.touch_down_on(0, hit.clone(), (100.0, 100.0).into(), now);
        let serial0 = state.seat.touch.last_down().expect("slot 0 serial").0;

        state.touch_down_on(1, hit, (200.0, 140.0).into(), now);
        let serial1 = state.seat.touch.last_down().expect("slot 1 serial").0;
        assert_ne!(serial0, serial1);

        // Both held slots resolve through held_press simultaneously.
        assert_eq!(
            state.seat.touch.held_press(serial0).map(|p| p.slot),
            Some(0)
        );
        assert_eq!(
            state.seat.touch.held_press(serial1).map(|p| p.slot),
            Some(1)
        );

        // Lifting slot 0 invalidates serial0 while slot 1 stays valid.
        state.touch_up_of(0, now);
        assert!(state.seat.touch.held_press(serial0).is_none());
        assert_eq!(
            state.seat.touch.held_press(serial1).map(|p| p.slot),
            Some(1)
        );

        // Cancelling a touch drag mid-flight via unset_touch_grab leaves no stale press.
        state.set_touch_grab(DragGrab::new(99, surface, None, Some(1)));
        state.unset_touch_grab();
        assert!(state.seat.touch.grab().is_none());
        assert!(state.seat.touch.press().is_none());
        assert!(state.seat.touch.held_press(serial1).is_none());

        let _ = finish_touch_client(&mut event_loop, &mut state, &done_tx, handle);
    }

    #[test]
    fn cancelling_sibling_slot_preserves_window_grab() {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        state.add_touchscreen();
        let client_a = attach_touch_client(&mut event_loop, &mut state, 2);
        let (surf_a1, surf_a2) = (&client_a.surfaces[0], &client_a.surfaces[1]);
        let now = InputTime::now();

        let place = |x, y| Point::from((x, y));
        let hit_a1: SurfaceHit = (surf_a1.clone(), (0.0, 0.0).into());
        let hit_a2: SurfaceHit = (surf_a2.clone(), (0.0, 0.0).into());
        state.finger_places.insert(0, place(100.0, 100.0));
        state
            .touches
            .insert(0, Finger::Surface(hit_a1.clone(), place(100.0, 100.0)));
        state.touch_down_on(0, hit_a1, place(100.0, 100.0), now);
        state.hold_window_by_finger(
            0,
            FingerGrab::Move(MoveGrab {
                start: place(100.0, 100.0),
                window: WindowId(1),
                origin: (50, 50).into(),
                unfill: false,
                by_touch: true,
            }),
        );
        state.finger_places.insert(1, place(200.0, 100.0));
        state
            .touches
            .insert(1, Finger::Surface(hit_a2.clone(), place(200.0, 100.0)));
        state.touch_down_on(1, hit_a2, place(200.0, 100.0), now);

        state.touch_cancelled(1);
        assert_eq!(state.seat.touch.window_slot(), Some(0));
        assert!(state.touches.contains_key(&0));
        assert!(!state.touches.contains_key(&1));

        state.touch_cancelled(0);
        assert!(state.seat.touch.window_slot().is_none());
        assert!(!state.touches.contains_key(&0));

        let _ = finish_touch_client(
            &mut event_loop,
            &mut state,
            &client_a.done_tx,
            client_a.handle,
        );
    }

    #[test]
    fn flush_touch_segment_emits_frame_on_reused_slot_boundary() {
        let (mut event_loop, mut state, surface, done_tx, handle) = state_with_touch_surface();
        let hit: SurfaceHit = (surface.clone(), (0.0, 0.0).into());
        let now = InputTime::now();

        state.finger_places.insert(0, (100.0, 100.0).into());
        state
            .touches
            .insert(0, Finger::Surface(hit.clone(), (100.0, 100.0).into()));
        state.touch_down_on(0, hit.clone(), (100.0, 100.0).into(), now);
        state.finger_places.insert(1, (200.0, 100.0).into());
        state
            .touches
            .insert(1, Finger::Surface(hit.clone(), (200.0, 100.0).into()));
        state.touch_down_on(1, hit, (200.0, 100.0).into(), now);
        state.touch_frame_end();

        // Up(1) splits into segment 1, then Down(1) + Up(0) run in segment 2;
        // each segment must end with its own wl_touch.frame (3 frames total).
        state.touch_up(1, now);
        state.touch_down(1, (220.0, 120.0).into(), now);
        state.touch_up(0, now);
        state.touch_frame();
        assert_eq!(state.seat.touch.unframed, Vec::<WlSurface>::new());

        let frames = finish_touch_client(&mut event_loop, &mut state, &done_tx, handle);
        assert_eq!(
            frames, 3,
            "reused-slot Up segment did not emit wl_touch.frame"
        );
    }
}
