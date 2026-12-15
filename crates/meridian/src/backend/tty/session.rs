//! The seat, taken through libseat (seatd or logind): the devices its
//! displays and inputs are opened from, and the session being sent away
//! to another terminal and back.

#![expect(
    unsafe_code,
    reason = "libseat hands the descriptor of a device it opens over raw"
)]

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
    path::Path,
    rc::Rc,
};

use calloop::ping::{self, PingSource};
use input::LibinputInterface;
use libseat::{Seat, SeatEvent};
use tracing::warn;

/// What happened to the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Another session has the seat: its devices are not ours to use.
    Paused,
    /// The seat is back.
    Activated,
}

#[derive(Clone)]
pub struct Session(Rc<Inner>);

struct Inner {
    seat: RefCell<Seat>,
    name: String,
    active: Cell<bool>,
    /// Devices handed to libinput via `open_restricted`, whose `OwnedFd`
    /// remains live until libinput passes it back to `close_restricted`.
    restricted: RefCell<Vec<libseat::Device>>,
    heard: Rc<RefCell<VecDeque<SeatEvent>>>,
}

struct ManagedFd<D, F: FnOnce(D)> {
    fd: Option<OwnedFd>,
    device: Option<D>,
    close: Option<F>,
}

impl<D, F: FnOnce(D)> ManagedFd<D, F> {
    fn new(fd: OwnedFd, device: D, close: F) -> Self {
        Self {
            fd: Some(fd),
            device: Some(device),
            close: Some(close),
        }
    }

    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd
            .as_ref()
            .expect("a seat descriptor lives until drop")
            .as_fd()
    }
}

impl<D, F: FnOnce(D)> Drop for ManagedFd<D, F> {
    fn drop(&mut self) {
        if let (Some(device), Some(close)) = (self.device.take(), self.close.take()) {
            close(device);
        }
        drop(self.fd.take());
    }
}

type SeatDevice = (Session, libseat::Device);

fn close_on_session((session, device): SeatDevice) {
    session.close_seat_device(device);
}

/// A device opened through the seat; dropping it closes the seat device by
/// its libseat device handle before closing the file descriptor.
pub struct SeatFd(ManagedFd<SeatDevice, fn(SeatDevice)>);

impl AsFd for SeatFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl AsRawFd for SeatFd {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.as_fd().as_raw_fd()
    }
}

impl Session {
    /// Takes the seat of the session Meridian runs in, with what wakes the
    /// loop to [`Session::dispatch`] when libseat speaks while opening or
    /// closing a device, where its descriptor may say nothing more.
    ///
    /// # Errors
    /// When neither seatd nor logind gives it.
    pub fn open() -> std::io::Result<(Self, PingSource)> {
        let (wake, woken) = ping::make_ping()?;
        let heard = Rc::new(RefCell::new(VecDeque::new()));
        let told = Rc::clone(&heard);
        let mut seat = Seat::open(move |_, event| {
            told.borrow_mut().push_back(event);
            wake.ping();
        })
        .map_err(std::io::Error::from)?;
        let name = seat.name().to_owned();
        seat.dispatch(0).map_err(std::io::Error::from)?;
        let active = matches!(heard.borrow_mut().pop_front(), Some(SeatEvent::Enable));
        let session = Self(Rc::new(Inner {
            seat: RefCell::new(seat),
            name,
            active: Cell::new(active),
            restricted: RefCell::default(),
            heard,
        }));
        Ok((session, woken))
    }

    pub fn seat(&self) -> &str {
        &self.0.name
    }

    pub fn is_active(&self) -> bool {
        self.0.active.get()
    }

    /// The descriptor libseat polls on, for the loop to watch.
    ///
    /// # Errors
    /// When libseat has none or it cannot be duplicated.
    pub fn watched(&self) -> std::io::Result<OwnedFd> {
        let mut seat = self.0.seat.borrow_mut();
        let fd = seat.get_fd().map_err(std::io::Error::from)?;
        fd.try_clone_to_owned()
    }

    /// Reads what libseat has to say: what happened to the session since.
    /// Call [`Session::ack_disable`] after handling [`Change::Paused`].
    ///
    /// # Errors
    /// When the seat cannot be read, as when its manager is gone.
    pub fn dispatch(&self) -> std::io::Result<Vec<Change>> {
        self.0
            .seat
            .borrow_mut()
            .dispatch(0)
            .map_err(std::io::Error::from)?;
        let heard: Vec<SeatEvent> = self.0.heard.borrow_mut().drain(..).collect();
        Ok(apply_seat_events(&self.0.active, heard))
    }

    /// Tells libseat the session finished pausing its devices and is ready
    /// to yield the seat.
    pub fn ack_disable(&self) {
        if let Err(error) = self.0.seat.borrow_mut().disable() {
            warn!(
                "the seat was not let go of: {}",
                std::io::Error::from(error)
            );
        }
    }

    /// Opens the device at `path` on the seat.
    ///
    /// # Errors
    /// When the seat is away or refuses the device.
    pub fn open_device(&self, path: &Path) -> std::io::Result<SeatFd> {
        let device = self
            .0
            .seat
            .borrow_mut()
            .open_device(&path)
            .map_err(std::io::Error::from)?;
        let raw = device.as_fd().as_raw_fd();
        // SAFETY: libseat opened this descriptor for the caller and keeps no
        // hold of it; SeatFd owns both the descriptor and the libseat handle.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        Ok(SeatFd(ManagedFd::new(
            fd,
            (self.clone(), device),
            close_on_session,
        )))
    }

    fn close_seat_device(&self, device: libseat::Device) {
        if let Err(error) = self.0.seat.borrow_mut().close_device(device) {
            warn!(
                "the seat did not take a device back: {}",
                std::io::Error::from(error)
            );
        }
    }

    /// Asks for the session on terminal `vt` to be brought to the front.
    ///
    /// # Errors
    /// When the seat refuses.
    pub fn change_vt(&self, vt: i32) -> std::io::Result<()> {
        self.0
            .seat
            .borrow_mut()
            .switch_session(vt)
            .map_err(std::io::Error::from)
    }
}

impl LibinputInterface for Session {
    fn open_restricted(&mut self, path: &Path, _: i32) -> Result<OwnedFd, i32> {
        let device = self
            .0
            .seat
            .borrow_mut()
            .open_device(&path)
            .map_err(|error| {
                std::io::Error::from(error)
                    .raw_os_error()
                    .unwrap_or(libc::EPERM)
            })?;
        let raw = device.as_fd().as_raw_fd();
        self.0.restricted.borrow_mut().push(device);
        // SAFETY: libseat opened this descriptor for libinput, which owns it
        // until it passes it back to `close_restricted`.
        Ok(unsafe { OwnedFd::from_raw_fd(raw) })
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        let raw = fd.as_raw_fd();
        let device = {
            let mut restricted = self.0.restricted.borrow_mut();
            restricted
                .iter()
                .position(|device| device.as_fd().as_raw_fd() == raw)
                .map(|at| restricted.swap_remove(at))
        };
        if let Some(device) = device {
            self.close_seat_device(device);
        }
        drop(fd);
    }
}

fn apply_seat_events(active: &Cell<bool>, events: Vec<SeatEvent>) -> Vec<Change> {
    events
        .into_iter()
        .map(|event| match event {
            SeatEvent::Enable => {
                active.set(true);
                Change::Activated
            }
            SeatEvent::Disable => {
                active.set(false);
                Change::Paused
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use rustix::fs::MemfdFlags;

    use super::*;

    #[test]
    fn seat_disable_event_marks_inactive_without_immediate_ack() {
        let active = Cell::new(true);
        let changes = apply_seat_events(&active, vec![SeatEvent::Disable]);
        assert_eq!(changes, vec![Change::Paused]);
        assert!(!active.get());

        let changes = apply_seat_events(&active, vec![SeatEvent::Enable]);
        assert_eq!(changes, vec![Change::Activated]);
        assert!(active.get());
    }

    fn fd_is_open(raw: std::os::fd::RawFd) -> bool {
        // SAFETY: `ManagedFd::drop` invokes the close callback before dropping `fd`,
        // so `raw` remains a valid open descriptor for the duration of this call.
        let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
        rustix::fs::fstat(borrowed).is_ok()
    }

    #[test]
    fn managed_fd_closes_by_device_id_before_closing_descriptor() {
        let closed = Rc::new(RefCell::new(Vec::<(i32, bool)>::new()));
        let fd_one = rustix::fs::memfd_create(c"seat-fd-1", MemfdFlags::CLOEXEC).expect("memfd 1");
        let raw_one = fd_one.as_raw_fd();
        let closed_one = Rc::clone(&closed);
        let handle_one = ManagedFd::new(fd_one, 101_i32, move |id| {
            closed_one.borrow_mut().push((id, fd_is_open(raw_one)));
        });
        drop(handle_one);

        // A subsequent open may reuse `raw_one`; its handle must close its own device id.
        let fd_two = rustix::fs::memfd_create(c"seat-fd-2", MemfdFlags::CLOEXEC).expect("memfd 2");
        let raw_two = fd_two.as_raw_fd();
        let closed_two = Rc::clone(&closed);
        let handle_two = ManagedFd::new(fd_two, 202_i32, move |id| {
            closed_two.borrow_mut().push((id, fd_is_open(raw_two)));
        });
        drop(handle_two);

        assert_eq!(*closed.borrow(), vec![(101, true), (202, true)]);
    }
}
