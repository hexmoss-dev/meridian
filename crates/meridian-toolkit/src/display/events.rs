#[cfg(feature = "own-drawing")]
use std::time::{Duration, Instant};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
};

use rustix::event::{PollFd, PollFlags, Timespec};
use wayland_client::{Connection, DispatchError, backend::WaylandError};

#[cfg(feature = "own-drawing")]
use super::Canvases;
use super::{Display, Heard, protocol::dispatch_until};
#[cfg(feature = "own-drawing")]
use crate::drawing::OwnDrawing;
use crate::{lock, seat};

impl Display {
    /// Sends what was asked for.
    pub fn flush(&self) {
        if self.0.lost.get() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        flush_or_arm(&self.0.connection, &self.0.writing, move || {
            if let Some(shared) = weak.upgrade() {
                Self(shared).lose();
            }
        });
    }

    fn lose(&self) {
        if self.0.lost.replace(true) {
            return;
        }
        tracing::error!("lost the compositor");
        self.0.reading.take();
        self.0.writing.borrow_mut().take();
        tell_each(&self.0.lost_told, |lost| lost());
    }

    /// Runs the thread's loop for as long as the compositor is there.
    pub fn run(&self, running: &mut meridian_loop::Loop) {
        while !self.0.lost.get() {
            if let Err(error) = running.turn(None) {
                tracing::error!("the loop stopped: {error}");
                return;
            }
        }
    }

    pub(crate) fn dispatch_until(&self, done: impl Fn(&Heard) -> bool) -> bool {
        if self.0.lost.get() {
            return false;
        }
        let result = {
            let mut heard = self.0.heard.borrow_mut();
            let mut queue = self.0.queue.borrow_mut();
            dispatch_until(&self.0.connection, &mut queue, &mut heard, done)
        };
        if let Err(error) = result {
            tracing::warn!("cannot take the compositor's events: {error}");
            if dispatch_lost(&error) {
                self.lose();
            }
            return false;
        }
        self.tell();
        true
    }

    /// Waits for the compositor to answer all asked so far, taking its
    /// events on the way.
    pub fn roundtrip(&self) {
        if self.0.lost.get() {
            return;
        }
        let answered = Arc::new(AtomicBool::new(false));
        self.0
            .connection
            .display()
            .sync(&self.0.handle, Arc::clone(&answered));
        if !self.dispatch_until(|_| answered.load(Ordering::Relaxed)) {
            tracing::warn!("the compositor did not answer");
        }
    }

    pub(super) fn read_as_events_come(&self) {
        let fd = match self.0.connection.backend().poll_fd().try_clone_to_owned() {
            Ok(fd) => fd,
            Err(error) => {
                tracing::error!("cannot wait for the compositor: {error}");
                return;
            }
        };
        let weak = Rc::downgrade(&self.0);
        let reading = meridian_loop::readable(fd, move || {
            let Some(shared) = weak.upgrade() else {
                return false;
            };
            if shared.lost.get() {
                return false;
            }
            let display = Self(shared);
            display.read();
            if display.0.lost.get() {
                return false;
            }
            // Taken at once, before the loop's idle callbacks run: a
            // component drawing now draws with what was read.
            display.take_events();
            if !display.0.lost.get() && hung_up(&display.0.connection) {
                display.lose();
                return false;
            }
            !display.0.lost.get()
        });
        match reading {
            Ok(reading) => {
                self.0.reading.replace(Some(reading));
            }
            Err(error) => tracing::error!("cannot wait for the compositor: {error}"),
        }
        let weak = Rc::downgrade(&self.0);
        meridian_loop::spawn(std::future::poll_fn(move |context| {
            let Some(shared) = weak.upgrade() else {
                return Poll::Ready(());
            };
            if shared.lost.get() {
                return Poll::Ready(());
            }
            let polled = {
                let mut heard = shared.heard.borrow_mut();
                shared
                    .queue
                    .borrow_mut()
                    .poll_dispatch_pending(context, &mut heard)
            };
            let display = Self(shared);
            display.answer_events();
            if let Poll::Ready(Err(error)) = polled {
                tracing::warn!("cannot take the compositor's events: {error}");
                if dispatch_lost(&error) {
                    display.lose();
                }
                return Poll::Ready(());
            }
            Poll::Pending
        }));
    }

    fn take_events(&self) {
        let taken = {
            let mut heard = self.0.heard.borrow_mut();
            self.0.queue.borrow_mut().dispatch_pending(&mut heard)
        };
        if let Err(error) = taken {
            tracing::warn!("cannot take the compositor's events: {error}");
            if dispatch_lost(&error) {
                self.lose();
            }
        }
        self.answer_events();
    }

    fn answer_events(&self) {
        self.flush();
        self.repeat();
        self.tell();
    }

    fn read(&self) {
        let connection = &self.0.connection;
        let read = match connection.prepare_read() {
            // Another reader sharing the connection may have read what woke
            // this up before it got ready: reading then waits for more to
            // come, which an idle compositor never sends. Once ready, what
            // is there stays until this reads along.
            Some(guard) => {
                let fd = guard.connection_fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                if rustix::event::poll(&mut fds, Some(&Timespec::default()))
                    .is_ok_and(|ready| ready > 0)
                {
                    guard.read().map(drop)
                } else {
                    Ok(())
                }
            }
            None => connection.backend().dispatch_inner_queue().map(drop),
        };
        if let Err(error) = read
            && !matches!(&error, WaylandError::Io(io)
                if io.kind() == std::io::ErrorKind::WouldBlock)
        {
            tracing::warn!("cannot read from the compositor: {error}");
            if connection_lost(&error) {
                self.lose();
            }
        }
    }

    fn repeat(&self) {
        let repeating = {
            let mut heard = self.0.heard.borrow_mut();
            if !std::mem::take(&mut heard.keys.rearm) {
                return;
            }
            heard.keys.repeating.clone()
        };
        self.0.repeat.take();
        let Some(repeating) = repeating else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        let delay = repeating.delay;
        let source = meridian_loop::after(delay, move || {
            if let Some(shared) = weak.upgrade() {
                Self(shared).repeat_again(&repeating);
            }
        });
        self.0.repeat.replace(Some(source));
    }

    fn repeat_again(&self, repeating: &seat::Repeating) {
        let weak = Rc::downgrade(&self.0);
        let held = repeating.clone();
        let source = meridian_loop::every(repeating.every, move || {
            if let Some(shared) = weak.upgrade() {
                Self(shared).press_again(&held);
            }
        });
        // The delay's own source ends as it returns.
        self.0.repeat.replace(Some(source));
        self.press_again(repeating);
    }

    fn press_again(&self, repeating: &seat::Repeating) {
        seat::repeat(&mut self.0.heard.borrow_mut(), repeating);
        self.tell();
    }

    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(clippy::unused_self, reason = "uses self when own-drawing is enabled")
    )]
    pub(crate) fn redraw_due(&self) {
        #[cfg(feature = "own-drawing")]
        if let Canvases::Own(drawing) = &self.0.globals.canvases {
            self.redraw_own(drawing);
        }
    }

    #[cfg(feature = "own-drawing")]
    pub(super) fn redraw_own(&self, drawing: &OwnDrawing) {
        let settled = drawing.redraw(Instant::now());
        self.flush();
        if settled {
            self.0.heard.borrow_mut().changed = true;
        }
        self.wake_at_rest(drawing.rests_at());
    }

    #[cfg(feature = "own-drawing")]
    fn wake_at_rest(&self, at: Option<Instant>) {
        self.0.resting.take();
        let Some(at) = at else {
            return;
        };
        // Whole milliseconds, rounded up, so that it never wakes before.
        let wait = at.saturating_duration_since(Instant::now());
        let wait = Duration::from_millis(
            u64::try_from(wait.as_micros().div_ceil(1000)).unwrap_or(u64::MAX),
        );
        let weak = Rc::downgrade(&self.0);
        let source = meridian_loop::after(wait, move || {
            if let Some(shared) = weak.upgrade() {
                Self(shared).tell();
            }
        });
        self.0.resting.replace(Some(source));
    }

    pub(crate) fn tell(&self) {
        self.read_dropped();
        self.hand_out_pictured();
        let locks: Vec<Rc<lock::Held>> = {
            let mut locks = self.0.locks.borrow_mut();
            locks.retain(|held| held.strong_count() > 0);
            locks.iter().filter_map(Weak::upgrade).collect()
        };
        for held in locks {
            held.tell();
        }
        let (changed, outputs, caps_lock, touchscreen, motor, files_lost) = {
            let mut heard = self.0.heard.borrow_mut();
            let files_lost = std::mem::take(&mut heard.clipboard_files_lost);
            let outputs = std::mem::take(&mut heard.outputs_changed);
            let caps_lock = std::mem::take(&mut heard.caps_lock_changed);
            let touchscreen = std::mem::take(&mut heard.touchscreen_changed);
            let motor = std::mem::take(&mut heard.motor_changed);
            (
                std::mem::take(&mut heard.changed),
                outputs.then(|| heard.outputs.listed()),
                caps_lock.then_some(heard.keys.caps_lock),
                touchscreen.then(|| !heard.touchscreens.is_empty()),
                motor.then_some(heard.motor),
                files_lost,
            )
        };
        if files_lost {
            tell_each(&self.0.clipboard_files_lost, |lost| lost());
        }
        if let Some(on) = caps_lock {
            tell_each(&self.0.caps_lock_changed, |changed| changed(on));
        }
        if let Some(there) = touchscreen {
            tell_each(&self.0.touchscreen_changed, |changed| changed(there));
        }
        if let Some(there) = motor {
            tell_each(&self.0.motor_changed, |changed| changed(there));
        }
        if let Some(outputs) = outputs {
            tell_each(&self.0.outputs_changed, |changed| changed(&outputs));
        }
        #[cfg(feature = "own-drawing")]
        let defer_redraw = changed && !self.0.changed.borrow().is_empty();
        if changed {
            tell_each(&self.0.changed, |changed| changed());
        }
        // When `changed` notified a runtime listener, its render pass processes
        // newly arrived input and calls `redraw_due()`, preventing animations
        // from consuming the frame callback ahead of input.
        #[cfg(feature = "own-drawing")]
        if !defer_redraw && let Canvases::Own(drawing) = &self.0.globals.canvases {
            self.redraw_own(drawing);
            if std::mem::take(&mut self.0.heard.borrow_mut().changed) {
                tell_each(&self.0.changed, |changed| changed());
            }
        }
    }
}

/// Calls each of `listeners` through `tell`, the list taken out while it
/// is told so that a listener may add another; those added go after it.
fn tell_each<F: ?Sized>(listeners: &RefCell<Vec<Box<F>>>, tell: impl Fn(&F)) {
    let told = listeners.take();
    for listener in &told {
        tell(listener);
    }
    let mut listeners = listeners.borrow_mut();
    let added = std::mem::replace(&mut *listeners, told);
    listeners.extend(added);
}

pub(super) fn flush_or_arm(
    connection: &Connection,
    writing: &Rc<RefCell<Option<meridian_loop::Source>>>,
    on_lost: impl Fn() + 'static,
) {
    match connection.flush() {
        Ok(()) => {
            writing.borrow_mut().take();
        }
        Err(WaylandError::Io(io)) if io.kind() == std::io::ErrorKind::WouldBlock => {
            arm_flush_retry(connection, writing, on_lost);
        }
        Err(error) => {
            tracing::warn!("cannot reach the compositor: {error}");
            if connection_lost(&error) {
                on_lost();
            }
        }
    }
}

fn arm_flush_retry(
    connection: &Connection,
    writing: &Rc<RefCell<Option<meridian_loop::Source>>>,
    on_lost: impl Fn() + 'static,
) {
    if writing.borrow().is_some() {
        return;
    }
    let fd = match connection.backend().poll_fd().try_clone_to_owned() {
        Ok(fd) => fd,
        Err(error) => {
            tracing::warn!("cannot wait to flush to the compositor: {error}");
            return;
        }
    };
    let conn = connection.clone();
    let slot = Rc::downgrade(writing);
    match meridian_loop::writable(fd, move || {
        let Some(slot) = slot.upgrade() else {
            return false;
        };
        match conn.flush() {
            Ok(()) => {
                if let Some(source) = slot.borrow_mut().take() {
                    source.keep();
                }
                false
            }
            Err(WaylandError::Io(io)) if io.kind() == std::io::ErrorKind::WouldBlock => true,
            Err(error) => {
                tracing::warn!("cannot reach the compositor: {error}");
                if let Some(source) = slot.borrow_mut().take() {
                    source.keep();
                }
                if connection_lost(&error) {
                    on_lost();
                }
                false
            }
        }
    }) {
        Ok(source) => {
            writing.borrow_mut().replace(source);
        }
        Err(error) => tracing::warn!("cannot wait to flush to the compositor: {error}"),
    }
}

fn hung_up(connection: &Connection) -> bool {
    let backend = connection.backend();
    let fd = backend.poll_fd();
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    rustix::event::poll(&mut fds, Some(&Timespec::default())).is_ok_and(|ready| ready > 0)
        && fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
}

fn connection_lost(error: &WaylandError) -> bool {
    match error {
        WaylandError::Protocol(_) => true,
        WaylandError::Io(io) => matches!(
            io.kind(),
            std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::NotConnected
        ),
    }
}

pub(super) fn dispatch_lost(error: &DispatchError) -> bool {
    matches!(error, DispatchError::Backend(backend) if connection_lost(backend))
}
