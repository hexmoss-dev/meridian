//! The clipboard and primary selection between X11 and Wayland apps: an X11
//! client's selection is offered to Wayland apps and read for them, and
//! what a Wayland app copied is offered to X11 clients and handed to them.
//! What is read either way goes through pipes, in chunks the other side
//! takes at its own pace, never held in full when it is large.

mod transfer;

use std::{collections::HashMap, os::fd::OwnedFd, time::Instant};

use rustix::fs::OFlags;
use x11rb::{
    connection::Connection as _,
    protocol::{
        xfixes::{ConnectionExt as _, SelectionEventMask, SelectionNotifyEvent as OwnerNotify},
        xproto::{
            Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property,
            PropertyNotifyEvent, Screen, SelectionNotifyEvent, SelectionRequestEvent,
            Window as XWindow, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

pub use self::transfer::refuse;
use self::transfer::{
    Incoming, MAX_INCOMING, Outgoing, STALLED, Stage, giving_way, grant, pipe, read_piece,
};
use super::{Failed, Handled, WmEvent, atoms::Atoms, properties::answer};
use crate::selection::MAX_TYPES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Selection {
    Clipboard,
    Primary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Selection(Selection),
    Drag,
}

struct Proxy {
    atom: Atom,
    window: XWindow,
    ours: bool,
    offered: Vec<String>,
    remote_atoms: HashMap<String, Atom>,
    taken: u32,
}

pub struct Selections {
    clipboard: Proxy,
    primary: Proxy,
    drag: Proxy,
    incoming: HashMap<XWindow, Incoming>,
    outgoing: HashMap<(XWindow, Atom), Outgoing>,
    names: HashMap<Atom, String>,
    interned: HashMap<String, Atom>,
    released: Vec<XWindow>,
}

impl Selections {
    pub fn new(
        conn: &RustConnection,
        screen: &Screen,
        atoms: &Atoms,
    ) -> Result<Self, x11rb::errors::ReplyOrIdError> {
        let clipboard = Proxy::new(conn, screen, atoms.CLIPBOARD)?;
        let primary = Proxy::new(conn, screen, atoms.PRIMARY)?;
        let drag = Proxy::new(conn, screen, atoms.XdndSelection)?;
        // X11 clients hand what they copied to a clipboard manager as they
        // exit; owning it, and refusing at once, spares them waiting for
        // one there is not.
        conn.set_selection_owner(
            clipboard.window,
            atoms.CLIPBOARD_MANAGER,
            x11rb::CURRENT_TIME,
        )?;
        Ok(Self {
            clipboard,
            primary,
            drag,
            incoming: HashMap::new(),
            outgoing: HashMap::new(),
            names: HashMap::new(),
            interned: HashMap::new(),
            released: Vec::new(),
        })
    }

    /// The windows the selections are handled on.
    pub fn owns(&self, window: XWindow) -> bool {
        window == self.clipboard.window
            || window == self.primary.window
            || window == self.drag.window
            || self.incoming.contains_key(&window)
    }

    /// Requestors done with, whose windows the manager stops listening to.
    pub fn take_released(&mut self) -> Vec<XWindow> {
        std::mem::take(&mut self.released)
            .into_iter()
            .filter(|&window| {
                !self
                    .outgoing
                    .iter()
                    .any(|(&(requestor, _), outgoing)| requestor == window && outgoing.chunked)
            })
            .collect()
    }

    /// The window a drag between X11 and Wayland apps is offered from.
    pub fn drag_window(&self) -> XWindow {
        self.drag.window
    }

    fn proxy(&mut self, of: Of) -> &mut Proxy {
        match of {
            Of::Selection(Selection::Clipboard) => &mut self.clipboard,
            Of::Selection(Selection::Primary) => &mut self.primary,
            Of::Drag => &mut self.drag,
        }
    }

    fn by_atom(&self, atom: Atom) -> Option<Of> {
        [
            (self.clipboard.atom, Of::Selection(Selection::Clipboard)),
            (self.primary.atom, Of::Selection(Selection::Primary)),
            (self.drag.atom, Of::Drag),
        ]
        .into_iter()
        .find_map(|(proxy, of)| (proxy == atom).then_some(of))
    }

    /// Offers `mime_types` to X11 clients in `selection`, or stops offering
    /// anything there.
    pub fn own(
        &mut self,
        conn: &RustConnection,
        selection: Selection,
        mime_types: Option<Vec<String>>,
    ) -> Handled {
        if let Some(mime_types) = mime_types {
            // Interned now, so TARGETS is answered without waiting.
            self.intern(conn, &mime_types)?;
            let proxy = self.proxy(Of::Selection(selection));
            proxy.offered = mime_types;
            proxy.remote_atoms.clear();
            proxy.ours = true;
            conn.set_selection_owner(proxy.window, proxy.atom, x11rb::CURRENT_TIME)?;
            return Ok(());
        }
        let proxy = self.proxy(Of::Selection(selection));
        if proxy.ours {
            proxy.ours = false;
            proxy.offered.clear();
            proxy.remote_atoms.clear();
            conn.set_selection_owner(x11rb::NONE, proxy.atom, proxy.taken)?;
        }
        Ok(())
    }

    /// Reads `selection`, which an X11 client owns, as `mime_type` into
    /// `fd`.
    pub fn read(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        screen: &Screen,
        selection: Selection,
        mime_type: &str,
        fd: OwnedFd,
    ) -> Handled {
        self.convert(
            conn,
            atoms,
            screen,
            Of::Selection(selection),
            mime_type,
            fd,
            x11rb::CURRENT_TIME,
        )
    }

    /// Reads the data of an X11 client's drag as `mime_type` into `fd`, at
    /// `time`, which the drag's source gave.
    pub fn read_drag(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        screen: &Screen,
        mime_type: &str,
        fd: OwnedFd,
        time: u32,
    ) -> Handled {
        self.convert(conn, atoms, screen, Of::Drag, mime_type, fd, time)
    }

    /// Offers the types of a Wayland drag to X11 clients, owning
    /// `XdndSelection` for it; their atoms, as XDND names types.
    pub fn offer_drag(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        mime_types: &[String],
    ) -> Result<Vec<Atom>, Failed> {
        self.intern(conn, mime_types)?;
        let types = self.offered_target_atoms(atoms, mime_types);
        self.drag.offered = mime_types.to_vec();
        self.drag.remote_atoms.clear();
        self.drag.ours = true;
        conn.set_selection_owner(self.drag.window, self.drag.atom, x11rb::CURRENT_TIME)?;
        Ok(types)
    }

    /// The mime types XDND types name, each once, of the first
    /// [`MAX_TYPES`].
    pub fn mime_types_of(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        targets: &[Atom],
    ) -> Result<Vec<String>, Failed> {
        self.resolve_targets_for(conn, atoms, Of::Drag, targets)
    }

    fn resolve_targets_for(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        of: Of,
        targets: &[Atom],
    ) -> Result<Vec<String>, Failed> {
        let targets = &targets[..targets.len().min(MAX_TYPES)];
        let mut asked = Vec::new();
        for target in missing_atoms(&self.names, self.interned.len(), atoms, targets) {
            asked.push((target, conn.get_atom_name(target)?));
        }
        for (target, cookie) in asked {
            if let Some(reply) = answer(cookie)?
                && let Ok(name) = String::from_utf8(reply.name)
            {
                self.interned.insert(name.clone(), target);
                self.names.insert(target, name);
            }
        }
        let entries: Vec<(Atom, Option<&str>)> = targets
            .iter()
            .map(|&target| (target, self.names.get(&target).map(String::as_str)))
            .collect();
        let (mime_types, remote) =
            resolve_remote_targets(&entries, atoms.UTF8_STRING, atoms.TEXT, STRING_ATOM);
        self.proxy(of).remote_atoms = remote;
        Ok(mime_types)
    }

    #[expect(clippy::too_many_arguments, reason = "a conversion's fields")]
    fn convert(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        screen: &Screen,
        of: Of,
        mime_type: &str,
        fd: OwnedFd,
        time: u32,
    ) -> Handled {
        let now = Instant::now();
        if self.incoming.len() >= MAX_INCOMING {
            let moved = (self.incoming.iter()).map(|(&window, incoming)| (window, incoming.moved));
            let Some(stalled) = giving_way(moved, now, STALLED) else {
                return Err(Failed::Refused(format!(
                    "a selection read past the {MAX_INCOMING} being read"
                )));
            };
            self.finish_incoming(conn, stalled)?;
        }
        let selection = self.proxy(of).atom;
        let target = match self.proxy(of).remote_atoms.get(mime_type).copied() {
            Some(atom) => atom,
            None => self.literal_atom_of(conn, mime_type)?,
        };
        if let Err(error) = rustix::fs::fcntl_setfl(&fd, OFlags::WRONLY | OFlags::NONBLOCK) {
            return Err(Failed::Refused(format!("a selection's pipe: {error}")));
        }
        let window = conn.generate_id()?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        conn.convert_selection(window, selection, target, atoms._WL_SELECTION, time)?;
        self.incoming.insert(
            window,
            Incoming {
                fd,
                stage: Stage::Converting,
                moved: now,
            },
        );
        Ok(())
    }

    /// A selection changed hands: an X11 client's is read for what it
    /// offers.
    pub fn owner_changed(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        event: &OwnerNotify,
    ) -> Result<Option<WmEvent>, Failed> {
        let Some(of) = self.by_atom(event.selection) else {
            return Ok(None);
        };
        let proxy = self.proxy(of);
        if event.owner == proxy.window {
            proxy.taken = event.selection_timestamp;
            return Ok(None);
        }
        proxy.ours = false;
        proxy.offered.clear();
        proxy.remote_atoms.clear();
        let Of::Selection(selection) = of else {
            return Ok(Some(if event.owner == x11rb::NONE {
                WmEvent::DragGone
            } else {
                WmEvent::DragStarted
            }));
        };
        if event.owner == x11rb::NONE {
            return Ok(Some(WmEvent::Cleared(selection)));
        }
        let window = proxy.window;
        conn.convert_selection(
            window,
            event.selection,
            atoms.TARGETS,
            atoms._WL_SELECTION,
            event.selection_timestamp,
        )?;
        Ok(None)
    }

    /// An owner answered a conversion: what an X11 client offers, or what
    /// it put for a Wayland app to read.
    pub fn notified(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        event: &SelectionNotifyEvent,
    ) -> Result<Option<WmEvent>, Failed> {
        if let Some(Of::Selection(selection)) = self.by_atom(event.selection)
            && event.requestor == self.proxy(Of::Selection(selection)).window
        {
            if event.target != atoms.TARGETS {
                return Ok(None);
            }
            return self.offered(conn, atoms, selection, event.property);
        }
        let Some(incoming) = self.incoming.get_mut(&event.requestor) else {
            return Ok(None);
        };
        if !matches!(incoming.stage, Stage::Converting) {
            return Ok(None);
        }
        if event.property == x11rb::NONE {
            self.finish_incoming(conn, event.requestor)?;
            return Ok(None);
        }
        let Some(piece) = read_piece(conn, atoms, event.requestor, 0)? else {
            self.finish_incoming(conn, event.requestor)?;
            return Ok(None);
        };
        incoming.moved = Instant::now();
        if piece.kind == atoms.INCR {
            // Deleting it asks for the first chunk.
            conn.delete_property(event.requestor, atoms._WL_SELECTION)?;
            incoming.stage = Stage::Waiting;
        } else {
            incoming.stage = Stage::Writing {
                data: piece.data,
                written: 0,
                next: piece.next,
                chunked: false,
            };
        }
        Ok(None)
    }

    fn offered(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        selection: Selection,
        property: Atom,
    ) -> Result<Option<WmEvent>, Failed> {
        if property == x11rb::NONE {
            return Ok(Some(WmEvent::Cleared(selection)));
        }
        let window = self.proxy(Of::Selection(selection)).window;
        let targets = answer(conn.get_property(
            true,
            window,
            atoms._WL_SELECTION,
            AtomEnum::ATOM,
            0,
            4096,
        )?)?;
        let targets: Vec<Atom> = targets
            .as_ref()
            .and_then(|reply| reply.value32())
            .map(|targets| {
                targets
                    .filter(|&target| {
                        ![
                            atoms.TARGETS,
                            atoms.TIMESTAMP,
                            atoms.MULTIPLE,
                            atoms.DELETE,
                            atoms.SAVE_TARGETS,
                            atoms.INCR,
                        ]
                        .contains(&target)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mime_types =
            self.resolve_targets_for(conn, atoms, Of::Selection(selection), &targets)?;
        Ok(Some(WmEvent::Offered(selection, mime_types)))
    }

    /// An X11 client asks for what a Wayland app copied: only while an X11
    /// window has the keyboard, so that X11 apps behind cannot read the
    /// clipboard. What is dragged is read where it is dropped, by then.
    pub fn requested(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        event: &SelectionRequestEvent,
        x11_focused: bool,
    ) -> Result<Option<WmEvent>, Failed> {
        let mut request = *event;
        // Clients from before ICCCM 2 name no property (ICCCM 2.2).
        if request.property == x11rb::NONE {
            request.property = request.target;
        }
        let Some(of) = self
            .by_atom(request.selection)
            .filter(|of| x11_focused || matches!(of, Of::Drag))
        else {
            refuse(conn, &request)?;
            return Ok(None);
        };
        let proxy = self.proxy(of);
        let stale = x11_time_before(request.time, proxy.taken);
        if !proxy.ours
            || request.owner != proxy.window
            || request.requestor == proxy.window
            || stale
        {
            refuse(conn, &request)?;
            return Ok(None);
        }
        let (taken, offered) = (proxy.taken, proxy.offered.clone());
        match request.target {
            target if target == atoms.TARGETS => {
                self.intern(conn, &offered)?;
                let mut targets = vec![atoms.TARGETS, atoms.TIMESTAMP];
                for atom in self.offered_target_atoms(atoms, &offered) {
                    if !targets.contains(&atom) {
                        targets.push(atom);
                    }
                }
                conn.change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    request.property,
                    AtomEnum::ATOM,
                    &targets,
                )?;
                grant(conn, &request)?;
            }
            target if target == atoms.TIMESTAMP => {
                conn.change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    request.property,
                    AtomEnum::INTEGER,
                    &[taken],
                )?;
                grant(conn, &request)?;
            }
            target if target == atoms.DELETE => grant(conn, &request)?,
            _ => return self.start_outgoing(conn, atoms, of, request, &offered),
        }
        Ok(None)
    }

    fn start_outgoing(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        of: Of,
        request: SelectionRequestEvent,
        offered: &[String],
    ) -> Result<Option<WmEvent>, Failed> {
        let target_name = self.atom_name(conn, atoms, request.target)?;
        let Some(mime_type) = match_offered_mime(
            offered,
            request.target,
            target_name.as_deref(),
            atoms.UTF8_STRING,
            atoms.TEXT,
            STRING_ATOM,
        ) else {
            refuse(conn, &request)?;
            return Ok(None);
        };
        let key = (request.requestor, request.property);
        if !self.room_for_outgoing(conn, key)? {
            refuse(conn, &request)?;
            return Ok(None);
        }
        let (read, write) = match pipe() {
            Ok(pipe) => pipe,
            Err(error) => {
                refuse(conn, &request)?;
                return Err(Failed::Refused(format!("no pipe for a selection: {error}")));
            }
        };
        self.give_up_outgoing(conn, key)?;
        self.outgoing.insert(
            key,
            Outgoing {
                request,
                fd: Some(read),
                data: Vec::new(),
                chunked: false,
                unread: false,
                ended: false,
                moved: Instant::now(),
            },
        );
        Ok(Some(match of {
            Of::Selection(selection) => WmEvent::Wanted {
                selection,
                mime_type,
                fd: write,
            },
            Of::Drag => WmEvent::DragWanted {
                mime_type,
                fd: write,
            },
        }))
    }

    /// A property changed on a transfer's window: the owner's next chunk
    /// came, or the requestor took the last one given.
    pub fn property_changed(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        event: &PropertyNotifyEvent,
    ) -> Handled {
        if event.state == Property::NEW_VALUE
            && event.atom == atoms._WL_SELECTION
            && let Some(incoming) = self.incoming.get_mut(&event.window)
            && matches!(incoming.stage, Stage::Waiting)
        {
            match read_piece(conn, atoms, event.window, 0)? {
                Some(piece) if !piece.data.is_empty() => {
                    incoming.moved = Instant::now();
                    incoming.stage = Stage::Writing {
                        data: piece.data,
                        written: 0,
                        next: piece.next,
                        chunked: true,
                    };
                }
                _ => self.finish_incoming(conn, event.window)?,
            }
            return Ok(());
        }
        if event.state == Property::DELETE
            && let Some(outgoing) = self.outgoing.get_mut(&(event.window, event.atom))
            && outgoing.chunked
        {
            outgoing.unread = false;
            outgoing.moved = Instant::now();
            if outgoing.ended {
                self.outgoing.remove(&(event.window, event.atom));
                self.released.push(event.window);
            }
        }
        Ok(())
    }

    /// A window is gone, and any transfer it took part in.
    pub fn window_destroyed(&mut self, window: XWindow) {
        self.incoming.remove(&window);
        self.outgoing
            .retain(|&(requestor, _), _| requestor != window);
    }

    fn literal_atom_of(&mut self, conn: &RustConnection, mime_type: &str) -> Result<Atom, Failed> {
        if let Some(&atom) = self.interned.get(mime_type) {
            return Ok(atom);
        }
        self.intern(conn, std::slice::from_ref(&mime_type.to_owned()))?;
        Ok(self.interned.get(mime_type).copied().unwrap_or(x11rb::NONE))
    }

    fn offered_target_atoms(&self, atoms: &Atoms, offered: &[String]) -> Vec<Atom> {
        let mut targets = Vec::new();
        let mut push = |atom: Atom| {
            if atom != x11rb::NONE && !targets.contains(&atom) {
                targets.push(atom);
            }
        };
        for mime_type in offered {
            if mime_type == "text/plain;charset=utf-8" {
                push(atoms.UTF8_STRING);
            }
            if let Some(&atom) = self.interned.get(mime_type) {
                push(atom);
            }
            if mime_type == "text/plain;charset=utf-8" || mime_type == "text/plain" {
                push(atoms.TEXT);
                push(STRING_ATOM);
            }
        }
        targets
    }

    fn intern(&mut self, conn: &RustConnection, mime_types: &[String]) -> Handled {
        let mut asked = Vec::new();
        for mime_type in missing_mime_types(&self.interned, self.names.len(), mime_types) {
            asked.push((mime_type, conn.intern_atom(false, mime_type.as_bytes())?));
        }
        for (mime_type, cookie) in asked {
            if let Some(reply) = answer(cookie)? {
                self.interned.insert(mime_type.to_owned(), reply.atom);
                self.names.insert(reply.atom, mime_type.to_owned());
            }
        }
        Ok(())
    }

    fn atom_name(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        target: Atom,
    ) -> Result<Option<String>, Failed> {
        if target == atoms.UTF8_STRING || target == atoms.TEXT || target == STRING_ATOM {
            return Ok(None);
        }
        if let Some(name) = self.names.get(&target) {
            return Ok(Some(name.clone()));
        }
        if let Some(reply) = answer(conn.get_atom_name(target)?)?
            && let Ok(name) = String::from_utf8(reply.name)
        {
            if self.names.len().max(self.interned.len()) < MAX_INTERNED_ATOMS {
                self.interned.insert(name.clone(), target);
                self.names.insert(target, name.clone());
            }
            return Ok(Some(name));
        }
        Ok(None)
    }
}

// Bounds X11 atom interning and cache growth across an Xwayland session.
const MAX_INTERNED_ATOMS: usize = 2048;

fn missing_mime_types<'a>(
    interned: &HashMap<String, Atom>,
    names_len: usize,
    mime_types: &'a [String],
) -> Vec<&'a str> {
    let budget = MAX_INTERNED_ATOMS.saturating_sub(interned.len().max(names_len));
    let mut selected = Vec::new();
    let mut seen = foldhash::HashSet::default();
    for mime_type in mime_types {
        if selected.len() >= budget {
            break;
        }
        let mime_type = mime_type.as_str();
        if !interned.contains_key(mime_type) && seen.insert(mime_type) {
            selected.push(mime_type);
        }
    }
    selected
}

fn missing_atoms(
    names: &HashMap<Atom, String>,
    interned_len: usize,
    atoms: &Atoms,
    targets: &[Atom],
) -> Vec<Atom> {
    let budget = MAX_INTERNED_ATOMS.saturating_sub(names.len().max(interned_len));
    let mut selected = Vec::new();
    let mut seen = foldhash::HashSet::default();
    for &target in targets {
        if selected.len() >= budget {
            break;
        }
        if target != atoms.TEXT
            && target != atoms.UTF8_STRING
            && target != STRING_ATOM
            && !names.contains_key(&target)
            && seen.insert(target)
        {
            selected.push(target);
        }
    }
    selected
}

impl Proxy {
    fn new(
        conn: &RustConnection,
        screen: &Screen,
        atom: Atom,
    ) -> Result<Self, x11rb::errors::ReplyOrIdError> {
        let window = conn.generate_id()?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        conn.xfixes_select_selection_input(
            window,
            atom,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )?;
        Ok(Self {
            atom,
            window,
            ours: false,
            offered: Vec::new(),
            remote_atoms: HashMap::new(),
            taken: x11rb::CURRENT_TIME,
        })
    }
}

const STRING_ATOM: Atom = 31;

fn x11_time_before(time: u32, reference: u32) -> bool {
    time != x11rb::CURRENT_TIME
        && reference != x11rb::CURRENT_TIME
        && time.wrapping_sub(reference).cast_signed() < 0
}

fn resolve_remote_targets(
    targets: &[(Atom, Option<&str>)],
    utf8_atom: Atom,
    text_atom: Atom,
    string_atom: Atom,
) -> (Vec<String>, HashMap<String, Atom>) {
    let mut mime_types = Vec::new();
    let mut best: HashMap<String, (u8, Atom)> = HashMap::new();
    for &(atom, name) in targets {
        let resolved = if atom == utf8_atom {
            Some(("text/plain;charset=utf-8", 2))
        } else if atom == text_atom {
            Some(("text/plain", 2))
        } else if atom == string_atom {
            Some(("text/plain", 1))
        } else {
            name.map(|mime| (mime, 3))
        };
        let Some((mime, rank)) = resolved else {
            continue;
        };
        if !best.contains_key(mime) {
            mime_types.push(mime.to_owned());
            best.insert(mime.to_owned(), (rank, atom));
        } else if let Some(entry) = best.get_mut(mime)
            && rank > entry.0
        {
            *entry = (rank, atom);
        }
    }
    let remote = best
        .into_iter()
        .map(|(mime, (_, atom))| (mime, atom))
        .collect();
    (mime_types, remote)
}

fn match_offered_mime(
    offered: &[String],
    target: Atom,
    target_name: Option<&str>,
    utf8_atom: Atom,
    text_atom: Atom,
    string_atom: Atom,
) -> Option<String> {
    if target == utf8_atom {
        return offered
            .iter()
            .find(|entry| entry.as_str() == "text/plain;charset=utf-8")
            .cloned();
    }
    if target == text_atom || target == string_atom {
        return offered
            .iter()
            .find(|entry| entry.as_str() == "text/plain")
            .or_else(|| {
                offered
                    .iter()
                    .find(|entry| entry.as_str() == "text/plain;charset=utf-8")
            })
            .cloned();
    }
    let name = target_name?;
    offered.iter().find(|entry| entry.as_str() == name).cloned()
}

#[cfg(test)]
mod tests;
