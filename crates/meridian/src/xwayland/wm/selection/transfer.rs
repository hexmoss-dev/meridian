use std::{
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    time::{Duration, Instant},
};

use rustix::{event::PollFlags, fs::OFlags, io::Errno, pipe::PipeFlags};
use tracing::debug;
use x11rb::{
    protocol::xproto::{
        Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, PropMode,
        SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Window as XWindow,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::Selections;
use crate::xwayland::wm::{
    Failed, Handled,
    atoms::Atoms,
    properties::answer,
    windows::{Windows, client_events},
};

/// The most of a selection put in one property; larger ones go in chunks
/// of it (ICCCM 2.7.2). Servers take far larger requests, but say nothing
/// of how large, so this stays at a size known to be taken.
const CHUNK: usize = 64 * 1024;
pub(super) const MAX_INCOMING: usize = 64;
const MAX_OUTGOING: usize = 64;
/// How long a transfer may move nothing before a new one takes its place
/// among the [`MAX_INCOMING`] or the [`MAX_OUTGOING`].
pub(super) const STALLED: Duration = Duration::from_secs(10);

pub(super) struct Incoming {
    pub(super) fd: OwnedFd,
    pub(super) stage: Stage,
    pub(super) moved: Instant,
}

pub(super) enum Stage {
    Converting,
    Waiting,
    Writing {
        data: Vec<u8>,
        written: usize,
        next: Option<u32>,
        chunked: bool,
    },
}

pub(super) struct Outgoing {
    pub(super) request: SelectionRequestEvent,
    pub(super) fd: Option<OwnedFd>,
    pub(super) data: Vec<u8>,
    pub(super) chunked: bool,
    pub(super) unread: bool,
    pub(super) ended: bool,
    pub(super) moved: Instant,
}

impl Selections {
    /// The pipes the manager waits on, and what for.
    pub fn waiting(&self) -> Vec<(BorrowedFd<'_>, PollFlags)> {
        let writing = self
            .incoming
            .values()
            .filter(|incoming| matches!(incoming.stage, Stage::Writing { .. }))
            .map(|incoming| (incoming.fd.as_fd(), PollFlags::OUT));
        let reading = self
            .outgoing
            .values()
            .filter(|outgoing| outgoing.data.len() < CHUNK)
            .filter_map(|outgoing| Some((outgoing.fd.as_ref()?.as_fd(), PollFlags::IN)));
        writing.chain(reading).collect()
    }

    /// Moves every transfer on as far as its pipe lets it.
    pub fn pump(&mut self, conn: &RustConnection, atoms: &Atoms, windows: &Windows) -> Handled {
        let windows_in: Vec<XWindow> = self.incoming.keys().copied().collect();
        for window in windows_in {
            self.pump_incoming(conn, atoms, window)?;
        }
        let keys: Vec<(XWindow, Atom)> = self.outgoing.keys().copied().collect();
        for key in keys {
            self.pump_outgoing(conn, atoms, windows, key)?;
        }
        Ok(())
    }

    fn pump_incoming(&mut self, conn: &RustConnection, atoms: &Atoms, window: XWindow) -> Handled {
        let Some(incoming) = self.incoming.get_mut(&window) else {
            return Ok(());
        };
        let Stage::Writing {
            data,
            written,
            next,
            chunked,
        } = &mut incoming.stage
        else {
            return Ok(());
        };
        loop {
            while *written < data.len() {
                match rustix::io::write(&incoming.fd, &data[*written..]) {
                    Ok(count) => {
                        *written += count;
                        incoming.moved = Instant::now();
                    }
                    Err(Errno::AGAIN) => return Ok(()),
                    Err(Errno::INTR) => {}
                    Err(error) => {
                        debug!("a selection's reader went away: {error}");
                        return self.finish_incoming(conn, window);
                    }
                }
            }
            // The next piece is read only once this one is out, so that a
            // property of any size holds one piece at a time.
            let Some(offset) = *next else {
                break;
            };
            let Some(piece) = read_piece(conn, atoms, window, offset)? else {
                return self.finish_incoming(conn, window);
            };
            incoming.moved = Instant::now();
            (*data, *written, *next) = (piece.data, 0, piece.next);
        }
        if *chunked {
            // Deleting it asks for the next chunk, only now that this one
            // is out: a slow reader slows the owner down.
            conn.delete_property(window, atoms._WL_SELECTION)?;
            incoming.stage = Stage::Waiting;
            Ok(())
        } else {
            self.finish_incoming(conn, window)
        }
    }

    pub(super) fn finish_incoming(&mut self, conn: &RustConnection, window: XWindow) -> Handled {
        if self.incoming.remove(&window).is_some() {
            conn.destroy_window(window)?;
        }
        Ok(())
    }

    fn pump_outgoing(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        windows: &Windows,
        key: (XWindow, Atom),
    ) -> Handled {
        let Some(outgoing) = self.outgoing.get_mut(&key) else {
            return Ok(());
        };
        let mut failed = false;
        while let Some(fd) = &outgoing.fd
            && outgoing.data.len() < CHUNK
        {
            let had = outgoing.data.len();
            outgoing.data.resize(CHUNK, 0);
            match rustix::io::read(fd, &mut outgoing.data[had..]) {
                Ok(0) => {
                    outgoing.data.truncate(had);
                    outgoing.fd = None;
                }
                Ok(count) => {
                    outgoing.data.truncate(had + count);
                    outgoing.moved = Instant::now();
                }
                Err(Errno::AGAIN) => {
                    outgoing.data.truncate(had);
                    break;
                }
                Err(Errno::INTR) => outgoing.data.truncate(had),
                Err(error) => {
                    debug!("a selection's writer failed: {error}");
                    outgoing.data.truncate(had);
                    outgoing.fd = None;
                    failed = true;
                }
            }
        }
        let request = outgoing.request;
        if !outgoing.chunked {
            if failed {
                self.outgoing.remove(&key);
                return refuse(conn, &request);
            }
            if outgoing.fd.is_none() {
                conn.change_property8(
                    PropMode::REPLACE,
                    request.requestor,
                    request.property,
                    request.target,
                    &outgoing.data,
                )?;
                self.outgoing.remove(&key);
                return grant(conn, &request);
            }
            if outgoing.data.len() < CHUNK {
                return Ok(());
            }
            // Too large for one property: given in chunks, each once the
            // requestor deleted the one before.
            conn.change_window_attributes(
                request.requestor,
                &ChangeWindowAttributesAux::new().event_mask(incr_mask(windows, request.requestor)),
            )?;
            conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                atoms.INCR,
                &[u32::try_from(CHUNK).unwrap_or(u32::MAX)],
            )?;
            outgoing.chunked = true;
            outgoing.unread = true;
            return grant(conn, &request);
        }
        if failed {
            outgoing.data.clear();
        }
        if outgoing.unread || outgoing.ended {
            return Ok(());
        }
        if outgoing.data.is_empty() && outgoing.fd.is_none() {
            conn.change_property8(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                request.target,
                &[],
            )?;
            outgoing.ended = true;
            outgoing.unread = true;
        } else if outgoing.data.len() >= CHUNK || outgoing.fd.is_none() {
            let rest = outgoing.data.split_off(outgoing.data.len().min(CHUNK));
            let chunk = std::mem::replace(&mut outgoing.data, rest);
            conn.change_property8(
                PropMode::REPLACE,
                request.requestor,
                request.property,
                request.target,
                &chunk,
            )?;
            outgoing.unread = true;
        }
        Ok(())
    }

    /// Whether `(requestor, property)` may be handed what it asks for now:
    /// past [`MAX_OUTGOING`], only in the place of the transfer stalled
    /// longest, which gives way.
    pub(super) fn room_for_outgoing(
        &mut self,
        conn: &RustConnection,
        key: (XWindow, Atom),
    ) -> Result<bool, Failed> {
        if self.outgoing.contains_key(&key) || self.outgoing.len() < MAX_OUTGOING {
            return Ok(true);
        }
        let moved = (self.outgoing.iter()).map(|(&transfer, outgoing)| (transfer, outgoing.moved));
        let Some(stalled) = giving_way(moved, Instant::now(), STALLED) else {
            return Ok(false);
        };
        self.give_up_outgoing(conn, stalled)?;
        Ok(true)
    }

    pub(super) fn give_up_outgoing(
        &mut self,
        conn: &RustConnection,
        key: (XWindow, Atom),
    ) -> Handled {
        match self.outgoing.remove(&key) {
            Some(stalled) if stalled.chunked => {
                if !stalled.ended {
                    let request = stalled.request;
                    conn.change_property8(
                        PropMode::REPLACE,
                        request.requestor,
                        request.property,
                        request.target,
                        &[],
                    )?;
                }
                self.released.push(key.0);
            }
            Some(stalled) => refuse(conn, &stalled.request)?,
            None => {}
        }
        Ok(())
    }
}

pub(super) struct Piece {
    pub(super) kind: Atom,
    pub(super) data: Vec<u8>,
    pub(super) next: Option<u32>,
}

pub(super) fn read_piece(
    conn: &RustConnection,
    atoms: &Atoms,
    window: XWindow,
    offset: u32,
) -> Result<Option<Piece>, x11rb::errors::ConnectionError> {
    let longs = (CHUNK / 4) as u32;
    let Some(reply) = answer(conn.get_property(
        false,
        window,
        atoms._WL_SELECTION,
        AtomEnum::ANY,
        offset,
        longs,
    )?)?
    else {
        return Ok(None);
    };
    let next = (reply.bytes_after > 0)
        .then(|| offset.checked_add(longs))
        .flatten();
    Ok(Some(Piece {
        kind: reply.type_,
        data: reply.value,
        next,
    }))
}

/// Of transfers by when each last moved, the one to give way to a new one
/// at `now`: the one stalled longest, once that is over `stalled`.
pub(super) fn giving_way<K: Copy>(
    moved: impl IntoIterator<Item = (K, Instant)>,
    now: Instant,
    stalled: Duration,
) -> Option<K> {
    let (key, last) = moved.into_iter().min_by_key(|&(_, last)| last)?;
    (now.duration_since(last) > stalled).then_some(key)
}

fn incr_mask(windows: &Windows, requestor: XWindow) -> EventMask {
    let base = EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY;
    if windows.is_client(requestor) {
        base | client_events()
    } else {
        base
    }
}

pub(super) fn pipe() -> rustix::io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC)?;
    rustix::fs::fcntl_setfl(&read, OFlags::NONBLOCK)?;
    Ok((read, write))
}

pub(super) fn grant(conn: &RustConnection, request: &SelectionRequestEvent) -> Handled {
    notify(conn, request, request.property)
}

pub fn refuse(conn: &RustConnection, request: &SelectionRequestEvent) -> Handled {
    notify(conn, request, x11rb::NONE)
}

fn notify(conn: &RustConnection, request: &SelectionRequestEvent, property: Atom) -> Handled {
    conn.send_event(
        false,
        request.requestor,
        EventMask::NO_EVENT,
        SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property,
        },
    )?;
    Ok(())
}
