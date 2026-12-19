//! A session taken over by a stream: everything moves to a display made for it
//! and the monitors leave the layout, so that nobody in the room sees or uses
//! the session and a game needs no placing. Someone at the PC brings up the lock
//! screen, on the monitors alone, while the stream goes on; unlocking there hands
//! the session back, with every window where it was.
//!
//! Connecting took the password, so a session locked is opened for the stream.
//! Locked from the stream's side it shows the lock there, and the password typed
//! there opens it again.

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use wayland_server::{
    Resource,
    protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
};
use zbus::message::{Flags, Message};

use crate::{
    cursor::{CursorIcon, CursorImage},
    geometry::{Logical, Physical, Point, Rectangle, Size},
    outputs::{Change, Mode, Output, Setting, carried},
    seat::{
        events::{AxisFrame, ButtonState, InputTime, KeyState},
        keyboard::{Keycode, KeysAside},
        pointer::PointerAside,
    },
    serial::Serial,
    session::{self, BusType},
    shell::output_area,
    state::{PcPointer, State},
    window::WindowId,
};

const DISPLAY_NAME: &str = "STREAM-1";
const AWAKE: Duration = Duration::from_secs(30);

/// The display a stream asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wanted {
    pub size: Size<i32, Physical>,
    pub millihertz: i32,
    pub scale: f64,
}

#[derive(Debug)]
struct Home {
    window: WindowId,
    output: Output,
    area: Rectangle<i32, Logical>,
    location: Point<i32, Logical>,
    floating: Option<Rectangle<i32, Logical>>,
    workspace: Option<usize>,
}

pub(crate) struct PcPointerEnter {
    pub surface: WlSurface,
    pub origin: Point<f64, Logical>,
    pub serial: Serial,
    pub location: Point<f64, Logical>,
}

pub struct StreamSession {
    display: Output,
    monitors: Vec<(Output, Change)>,
    homes: Vec<Home>,
    awake_until: Option<Instant>,
    keys: Option<KeysAside>,
    pointer: PointerAside,
    touch_finger: Option<u32>,
    last_key_at_pc: bool,
}

impl StreamSession {
    /// Whether someone at the PC has the monitors lit.
    pub fn awake(&self) -> bool {
        self.awake_until.is_some()
    }
}

impl State {
    /// Moves the session to a display as `wanted`, or fits the one it is on
    /// already, for the stream that gave the password: a lock is opened for it.
    ///
    /// # Errors
    /// When the display cannot be made.
    pub(crate) fn take_session(&mut self, wanted: Wanted) -> anyhow::Result<Output> {
        self.open_lock_for_stream();
        if let Some(session) = &self.stream_session {
            let display = session.display.clone();
            self.fit_stream_display(&display, wanted)?;
            self.set_lit(&display, true);
            return Ok(display);
        }
        let monitors: Vec<(Output, Change)> = self
            .heads
            .iter()
            .filter(|head| self.enabled(&head.output))
            .map(|head| (head.output.clone(), as_it_is(self, &head.output)))
            .collect();
        let homes = self.window_homes();
        let display = self.add_output(
            Some(wanted.size),
            Some(wanted.millihertz),
            Some(DISPLAY_NAME),
        )?;
        self.shell.stream_display = Some(display.clone());
        self.stream_session = Some(StreamSession {
            display: display.clone(),
            monitors: monitors.clone(),
            homes,
            awake_until: None,
            keys: None,
            pointer: PointerAside::default(),
            touch_finger: None,
            last_key_at_pc: false,
        });
        let mut settings: Vec<(Output, Setting)> = monitors
            .into_iter()
            .map(|(monitor, _)| (monitor, Setting::Disabled))
            .collect();
        settings.push((
            display.clone(),
            Setting::Enabled(Change {
                position: Some((0, 0).into()),
                scale: Some(wanted.scale),
                ..Change::default()
            }),
        ));
        if let Err(error) = self.configure_outputs(settings, false) {
            self.hand_session_back();
            return Err(error.into());
        }
        let area = output_area(&display).to_f64();
        self.pointer_moved(
            (
                area.loc.x + area.size.w / 2.0,
                area.loc.y + area.size.h / 2.0,
            )
                .into(),
            InputTime::now(),
        );
        self.update_keyboard_focus();
        self.publish_outputs();
        Ok(display)
    }

    /// Makes the stream's display what is wanted now.
    ///
    /// # Errors
    /// When the display cannot take it.
    pub(crate) fn fit_stream_display(
        &mut self,
        display: &Output,
        wanted: Wanted,
    ) -> anyhow::Result<()> {
        let mode = Mode {
            size: wanted.size,
            refresh: wanted.millihertz,
        };
        if display.current_mode() == Some(mode)
            && (display.current_scale() - wanted.scale).abs() < f64::EPSILON
        {
            return Ok(());
        }
        display.add_mode(mode);
        self.configure_outputs(
            vec![(
                display.clone(),
                Setting::Enabled(Change {
                    mode: Some(mode),
                    scale: Some(wanted.scale),
                    ..Change::default()
                }),
            )],
            false,
        )?;
        self.publish_outputs();
        Ok(())
    }

    pub(crate) fn stream_monitor_plugged(&mut self, output: &Output) -> bool {
        let Some(session) = &mut self.stream_session else {
            return false;
        };
        session.monitors.push((output.clone(), Change::default()));
        true
    }

    pub(crate) fn stream_left(&mut self, output: &Output) {
        if self.shell.stream_display.as_ref() == Some(output) {
            self.set_lit(output, false);
        }
    }

    fn window_homes(&self) -> Vec<Home> {
        self.shell
            .windows
            .iter()
            .filter_map(|window| {
                let output = self.home_of(window)?;
                let workspace = self
                    .shell
                    .workspaces
                    .row(&output.name())
                    .and_then(|row| row.index_of(window.workspace));
                Some(Home {
                    window: window.id,
                    area: output_area(&output),
                    output,
                    location: window.location,
                    floating: window.floating,
                    workspace,
                })
            })
            .collect()
    }

    fn open_lock_for_stream(&mut self) {
        let Some(locked) = self.shell.locked.take() else {
            return;
        };
        locked.give_up();
        self.repoint(InputTime::now());
        self.update_keyboard_focus();
    }

    /// Input from the PC's own devices: it goes nowhere near the session's
    /// windows, and lights the monitors with the lock on them. Someone is at the
    /// PC all the same, so idle ends and displays turned dark come back.
    pub(crate) fn input_at_pc(&mut self) {
        if self.stream_session.is_none() {
            return;
        }
        self.seat_used();
        let now = Instant::now();
        let Some(session) = &mut self.stream_session else {
            return;
        };
        let asleep = session.awake_until.replace(now + AWAKE).is_none();
        if !asleep {
            return;
        }
        // The monitors light when the lock is there to show: nothing of the
        // session comes before it.
        if self.shell.locked.is_none() {
            ask_for_lock(session::bus_address(&self.environment, BusType::System));
        } else {
            self.light_monitors();
        }
        self.wait_for_pc_to_rest(AWAKE);
    }

    pub(crate) fn light_monitors(&mut self) {
        let Some(session) = &self.stream_session else {
            return;
        };
        let monitors = session.monitors.clone();
        let right = output_area(&session.display);
        let min_x = monitors
            .iter()
            .map(|(_, change)| change.position.unwrap_or_default().x)
            .min()
            .unwrap_or(0);
        let offset_x = right.size.w - min_x;
        let settings = monitors
            .into_iter()
            .map(|(monitor, mut change)| {
                // Beside the display, where the stream's pointer cannot reach.
                let at = change.position.unwrap_or_default();
                change.position = Some((offset_x + at.x, at.y).into());
                (monitor, Setting::Enabled(change))
            })
            .collect();
        if let Err(error) = self.configure_outputs(settings, false) {
            tracing::warn!("the monitors stay dark: {error}");
        }
        self.init_pc_pointer();
        self.sync_pc_pointer();
        self.publish_outputs();
        self.queue_frame();
    }

    fn wait_for_pc_to_rest(&self, after: Duration) {
        let timer = self
            .loop_handle
            .insert_source(Timer::from_duration(after), |at, (), state| {
                let until = state
                    .stream_session
                    .as_ref()
                    .and_then(|session| session.awake_until);
                match until {
                    Some(until) if until > at => TimeoutAction::ToInstant(until),
                    Some(_) => {
                        state.pc_rests();
                        TimeoutAction::Drop
                    }
                    None => TimeoutAction::Drop,
                }
            });
        if let Err(error) = timer {
            tracing::warn!("the monitors would stay lit: {error}");
        }
    }

    fn pc_rests(&mut self) {
        self.clear_pc_input();
        let Some(session) = &mut self.stream_session else {
            return;
        };
        session.awake_until = None;
        let settings = session
            .monitors
            .iter()
            .map(|(monitor, _)| (monitor.clone(), Setting::Disabled))
            .collect();
        if let Err(error) = self.configure_outputs(settings, false) {
            tracing::warn!("the monitors stay lit: {error}");
        }
        if self
            .shell
            .locked
            .as_ref()
            .is_some_and(crate::lock::Locked::monitors_only)
            && let Some(locked) = self.shell.locked.take()
        {
            locked.give_up();
        }
        self.update_keyboard_focus();
        self.repick();
        self.publish_outputs();
        self.queue_frame();
    }

    pub(crate) fn key_at_pc(&mut self, code: Keycode, state: KeyState, time: InputTime) -> bool {
        self.input_at_pc();
        let locked_whole = self
            .shell
            .locked
            .as_ref()
            .is_some_and(|locked| !locked.monitors_only());
        if locked_whole {
            if let Some(session) = &mut self.stream_session {
                session.last_key_at_pc = true;
            }
            return false;
        }
        let Some(surface) = self.lock_on_monitors() else {
            return true;
        };
        let Some(session) = &mut self.stream_session else {
            return true;
        };
        let keys = session
            .keys
            .get_or_insert_with(|| self.seat.keyboard.keys_aside());
        self.seat
            .keyboard
            .send_aside(keys, &surface, code, state, time);
        true
    }

    pub(crate) fn key_from_stream(&mut self) {
        if let Some(session) = &mut self.stream_session {
            session.last_key_at_pc = false;
        }
    }

    pub(crate) fn unlocked_with_stream(&mut self, monitors_only: bool) {
        let Some(session) = &self.stream_session else {
            return;
        };
        if monitors_only || session.last_key_at_pc {
            self.hand_session_back();
        } else if session.awake() {
            self.pc_rests();
        } else {
            self.clear_pc_input();
        }
    }

    fn clear_pc_input(&mut self) {
        self.shell.pc_pointer = None;
        if let Some(session) = &mut self.stream_session {
            session.touch_finger = None;
            if let Some(mut keys) = session.keys.take() {
                self.seat.keyboard.leave_aside(&mut keys);
            }
            self.seat.pointer.leave_aside(&mut session.pointer);
        }
    }

    fn monitor_bounds(&self) -> Option<Rectangle<i32, Logical>> {
        self.shell
            .outputs
            .iter()
            .filter(|output| self.shell.stream_display.as_ref() != Some(*output))
            .map(output_area)
            .reduce(Rectangle::merge)
    }

    fn init_pc_pointer(&mut self) {
        let Some(bounds) = self.monitor_bounds() else {
            return;
        };
        if self
            .shell
            .pc_pointer
            .as_ref()
            .is_some_and(|pc| bounds.to_f64().contains(pc.location))
        {
            return;
        }
        let first = self
            .shell
            .outputs
            .iter()
            .find(|output| self.shell.stream_display.as_ref() != Some(*output))
            .map_or(bounds, output_area);
        let center = Point::from((
            f64::from(first.loc.x) + f64::from(first.size.w) / 2.0,
            f64::from(first.loc.y) + f64::from(first.size.h) / 2.0,
        ));
        let image = CursorImage::Named(CursorIcon::Default);
        self.shell.cursor.ensure_loaded(&image);
        self.shell.pc_pointer = Some(PcPointer {
            location: center,
            image,
        });
    }

    pub(crate) fn sync_pc_pointer(&mut self) {
        if self.stream_session.is_none() || self.lock_on_monitors().is_none() {
            return;
        }
        self.init_pc_pointer();
        let Some(location) = self.shell.pc_pointer.as_ref().map(|pc| pc.location) else {
            return;
        };
        let under = self.monitor_lock_surface_under(location);
        if let Some((surface, _)) = &under {
            self.leave_pointer_if_client(surface);
        }
        if let Some(session) = &mut self.stream_session {
            self.seat
                .pointer
                .motion_aside(&mut session.pointer, under, location, InputTime::now());
        }
    }

    pub(crate) fn leave_pc_pointer_if_client(&mut self, surface: &WlSurface) {
        let Some(session) = &mut self.stream_session else {
            return;
        };
        if session
            .pointer
            .current_focus()
            .is_some_and(|focused| focused.id().same_client_as(&surface.id()))
        {
            self.seat.pointer.leave_aside(&mut session.pointer);
        }
    }

    pub(crate) fn pc_pointer_cursor_allowed(&self, object: &impl Resource, serial: Serial) -> bool {
        self.stream_session
            .as_ref()
            .is_some_and(|session| session.pointer.cursor_allowed(object, serial))
    }

    pub(crate) fn pc_pointer_enter_for(&self, wl_pointer: &WlPointer) -> Option<PcPointerEnter> {
        let session = self.stream_session.as_ref()?;
        let pc = self.shell.pc_pointer.as_ref()?;
        let serial = session.pointer.last_enter()?;
        let (surface, origin) = self.monitor_lock_surface_under(pc.location)?;
        if session.pointer.current_focus() == Some(&surface)
            && wl_pointer.id().same_client_as(&surface.id())
        {
            Some(PcPointerEnter {
                surface,
                origin,
                serial,
                location: pc.location,
            })
        } else {
            None
        }
    }

    pub(crate) fn set_pc_cursor_image(&mut self, image: CursorImage) {
        self.shell.cursor.ensure_loaded(&image);
        if let Some(pc) = &mut self.shell.pc_pointer {
            pc.image = image;
            self.queue_frame();
        }
    }

    pub(crate) fn pc_pointer_moved_by(&mut self, delta: Point<f64, Logical>, time: InputTime) {
        self.input_at_pc();
        if self.lock_on_monitors().is_none() {
            return;
        }
        self.init_pc_pointer();
        let Some(bounds) = self.monitor_bounds() else {
            return;
        };
        let Some(current) = self.shell.pc_pointer.as_ref().map(|pc| pc.location) else {
            return;
        };
        let target = crate::virtual_pointer::clamp_to_bounds(bounds.to_f64(), current + delta);
        self.move_pc_pointer_to(target, time);
    }

    pub(crate) fn pc_pointer_moved_absolute(&mut self, normalized: (f64, f64), time: InputTime) {
        self.input_at_pc();
        if self.lock_on_monitors().is_none() {
            return;
        }
        let Some(bounds) = self.monitor_bounds() else {
            return;
        };
        let target = Point::from((
            f64::from(bounds.loc.x) + normalized.0.clamp(0.0, 1.0) * f64::from(bounds.size.w),
            f64::from(bounds.loc.y) + normalized.1.clamp(0.0, 1.0) * f64::from(bounds.size.h),
        ));
        self.move_pc_pointer_to(
            crate::virtual_pointer::clamp_to_bounds(bounds.to_f64(), target),
            time,
        );
    }

    pub(crate) fn pc_pointer_moved(&mut self, location: Point<f64, Logical>, time: InputTime) {
        self.input_at_pc();
        if self.lock_on_monitors().is_none() {
            return;
        }
        let Some(bounds) = self.monitor_bounds() else {
            return;
        };
        self.move_pc_pointer_to(
            crate::virtual_pointer::clamp_to_bounds(bounds.to_f64(), location),
            time,
        );
    }

    fn move_pc_pointer_to(&mut self, location: Point<f64, Logical>, time: InputTime) {
        self.init_pc_pointer();
        if let Some(pc) = &mut self.shell.pc_pointer {
            pc.location = location;
        }
        let under = self.monitor_lock_surface_under(location);
        if let Some((surface, _)) = &under {
            self.leave_pointer_if_client(surface);
        }
        if let Some(session) = &mut self.stream_session {
            self.seat
                .pointer
                .motion_aside(&mut session.pointer, under, location, time);
        }
        self.queue_frame();
    }

    pub(crate) fn pc_pointer_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        self.input_at_pc();
        if self.lock_on_monitors().is_none() {
            return;
        }
        self.sync_pc_pointer();
        if let Some(session) = &mut self.stream_session {
            session.last_key_at_pc = true;
        }
        if state == ButtonState::Pressed
            && self.locked()
            && let Some(location) = self.shell.pc_pointer.as_ref().map(|pc| pc.location)
        {
            self.press_lock(location);
        }
        if let Some(session) = &mut self.stream_session {
            self.seat.pointer.button_aside(
                &mut session.pointer,
                button,
                state,
                Serial::next(),
                time,
            );
        }
        self.queue_frame();
    }

    pub(crate) fn pc_pointer_scrolled(&mut self, frame: AxisFrame) {
        self.input_at_pc();
        if self.lock_on_monitors().is_none() {
            return;
        }
        self.sync_pc_pointer();
        if let Some(session) = &self.stream_session {
            self.seat.pointer.axis_aside(&session.pointer, frame);
        }
    }

    pub(crate) fn pc_touch_down(&mut self, finger: u32, normalized: (f64, f64), time: InputTime) {
        self.input_at_pc();
        if self.lock_on_monitors().is_none() {
            return;
        }
        let Some(session) = &mut self.stream_session else {
            return;
        };
        if session.touch_finger.is_some() {
            return;
        }
        session.touch_finger = Some(finger);
        self.pc_pointer_moved_absolute(normalized, time);
        self.pc_pointer_button(crate::pointer::BTN_LEFT, ButtonState::Pressed, time);
    }

    pub(crate) fn pc_touch_moved(&mut self, finger: u32, normalized: (f64, f64), time: InputTime) {
        self.input_at_pc();
        if self
            .stream_session
            .as_ref()
            .is_some_and(|session| session.touch_finger == Some(finger))
        {
            self.pc_pointer_moved_absolute(normalized, time);
        }
    }

    pub(crate) fn pc_touch_up(&mut self, finger: u32, time: InputTime) {
        self.input_at_pc();
        let active = self
            .stream_session
            .as_mut()
            .and_then(|session| session.touch_finger.take_if(|id| *id == finger))
            .is_some();
        if active {
            self.pc_pointer_button(crate::pointer::BTN_LEFT, ButtonState::Released, time);
        }
    }

    pub(crate) fn pc_touch_cancelled(&mut self, finger: u32, time: InputTime) {
        self.pc_touch_up(finger, time);
    }

    pub(crate) fn hand_session_back(&mut self) {
        self.clear_pc_input();
        let Some(session) = self.stream_session.take() else {
            return;
        };
        self.shell.stream_display = None;
        let settings = session
            .monitors
            .iter()
            .map(|(monitor, change)| (monitor.clone(), Setting::Enabled(change.clone())))
            .collect();
        if let Err(error) = self.configure_outputs(settings, false) {
            tracing::warn!("the monitors did not come back as they were: {error}");
        }
        if let Err(error) = self.remove_output(&session.display) {
            tracing::warn!("the stream's display stays: {error}");
        }
        for home in &session.homes {
            self.put_window_back(home);
        }
        self.wake_outputs();
        if let Some(monitor) = self.shell.outputs.first() {
            let area = output_area(monitor).to_f64();
            let middle = (
                area.loc.x + area.size.w / 2.0,
                area.loc.y + area.size.h / 2.0,
            );
            self.pointer_moved(middle.into(), InputTime::now());
        }
        self.update_keyboard_focus();
        self.publish_outputs();
    }

    fn put_window_back(&mut self, home: &Home) {
        if !self.enabled(&home.output) {
            return;
        }
        let area = output_area(&home.output);
        let workspace = home.workspace.and_then(|at| {
            self.shell
                .workspaces
                .row(&home.output.name())
                .and_then(|row| row.ids().get(at).copied())
        });
        let Some(window) = self.shell.window_mut(home.window) else {
            return;
        };
        let size = window.frame().size;
        window.location = carried(home.location, size, home.area, area);
        if let Some(floating) = home.floating {
            window.floating = Some(Rectangle::new(
                carried(floating.loc, floating.size, home.area, area),
                floating.size,
            ));
        }
        if let Some(workspace) = workspace {
            window.workspace = workspace;
        }
        window.move_fit_to(&home.output);
        self.refit(home.window);
    }
}

fn as_it_is(state: &State, output: &Output) -> Change {
    Change {
        mode: output.current_mode(),
        position: Some(output.current_location()),
        transform: Some(output.current_transform()),
        scale: Some(output.current_scale()),
        variable_refresh_rate: state
            .heads
            .iter()
            .find(|head| head.output == *output)
            .map(|head| head.variable_refresh_rate),
    }
}

fn ask_for_lock(address: Option<String>) {
    let asking = std::thread::Builder::new()
        .name("lock".to_owned())
        .spawn(move || {
            let Some(bus) = session::system_bus(address.as_deref()) else {
                return;
            };
            // `auto` is the caller's own session, which needs no grant to lock.
            let asked = Message::method_call("/org/freedesktop/login1/session/auto", "Lock")
                .and_then(|call| call.destination("org.freedesktop.login1"))
                .and_then(|call| call.interface("org.freedesktop.login1.Session"))
                .and_then(|call| call.with_flags(Flags::NoReplyExpected))
                .and_then(|call| call.build(&()))
                .and_then(|call| bus.send(&call));
            if let Err(error) = asked {
                tracing::warn!("cannot ask for the lock: {error}");
            }
        });
    if let Err(error) = asking {
        tracing::warn!("cannot ask for the lock: {error}");
    }
}

#[cfg(test)]
mod tests {
    use calloop::EventLoop;

    use super::*;
    use crate::config::{BackendKind, Config, SettingsSource};

    #[test]
    fn take_session_rolls_back_when_configure_outputs_fails() {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((64, 48))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        let monitor = state.shell.outputs[0].clone();

        let result = state.take_session(Wanted {
            size: (1280, 720).into(),
            millihertz: 60_000,
            scale: 0.0,
        });
        assert!(result.is_err());
        assert!(state.stream_session.is_none());
        assert!(state.shell.stream_display.is_none());
        assert!(state.enabled(&monitor));
        assert!(
            state
                .heads
                .iter()
                .all(|head| head.output.name() != DISPLAY_NAME)
        );
    }

    #[test]
    fn cursor_is_painted_on_lit_host_monitor_during_active_stream() {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((320, 240))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        let monitor = state.shell.outputs[0].clone();

        state
            .take_session(Wanted {
                size: (640, 480).into(),
                millihertz: 60_000,
                scale: 1.0,
            })
            .expect("take session");
        state.light_monitors();

        let now = Instant::now();
        let mut panes = crate::render::glass::Panes::default();
        let painted = state.backend.gpu_mut().output_elements(
            &monitor,
            &crate::render::target::Target::SDR,
            &mut state.shell,
            now,
            true,
            &mut panes,
        );
        let monitor_rect = Rectangle::from_size((320, 240).into());
        let cursor_on_monitor = painted.elements[painted.cursor.clone()]
            .iter()
            .any(|element| element.geometry.overlaps(monitor_rect));
        assert!(
            cursor_on_monitor,
            "host monitor must paint a pointer cursor inside its bounds while lit during a stream"
        );
    }
}
