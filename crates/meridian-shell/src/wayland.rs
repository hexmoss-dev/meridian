//! The shell's part of the toolkit's connection to the compositor: every
//! window in the session, where it is and the icon it set, the workspaces,
//! pictures of displays, the clipboard, and the idle inhibitor that goes on
//! a surface the shell always shows, which is why it has to be the
//! toolkit's connection and not one of its own.
//!
//! What the compositor sends for this module goes to a queue of its own. The
//! toolkit reads the socket too, and whichever reads also takes this queue's
//! events off it, so a thread takes part in every read the way libwayland
//! lets several readers share one socket, and moves them on to the queue,
//! which wakes the main loop to dispatch them.

mod clipboard;
mod dispatch;
mod typing;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    future::Future,
    os::fd::OwnedFd,
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
    task::Poll,
    thread,
};

use meridian_locale::tr;
use meridian_protocols::{
    app_menu::snapshot::MenuSnapshot,
    idle_inhibit::client::{
        meridian_idle_inhibit_v1::MeridianIdleInhibitV1,
        meridian_idle_inhibitor_v1::MeridianIdleInhibitorV1,
    },
};
use meridian_toolkit::Image;
use wayland_client::{
    Connection, EventQueue, QueueHandle,
    backend::WaylandError,
    globals::registry_queue_init,
    protocol::{wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::{
    ext::data_control::v1::client::ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext::workspace::v1::client::{
        ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1,
        ext_workspace_handle_v1::ExtWorkspaceHandleV1,
        ext_workspace_manager_v1::ExtWorkspaceManagerV1,
    },
    wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
    },
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
    zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
};

use self::{clipboard::Clipboard, dispatch::CaughtUp};
use crate::protocols::{
    app_menu::{
        meridian_app_menu_host_v1::MeridianAppMenuHostV1,
        meridian_app_menu_output_v1::MeridianAppMenuOutputV1,
        meridian_app_menu_window_v1::MeridianAppMenuWindowV1,
    },
    window_boxes::{
        meridian_window_box_v1::MeridianWindowBoxV1,
        meridian_window_boxes_v1::MeridianWindowBoxesV1,
    },
    window_icons::{
        meridian_window_icon_v1::MeridianWindowIconV1,
        meridian_window_icons_v1::MeridianWindowIconsV1,
    },
};

/// An app-delegated request (from unhandled `F10` or `Alt+<mnemonic>`) asking
/// the panel on `output` to open a top-level menu for `window_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMenuRequest {
    pub window_id: u32,
    pub top_item_id: u32,
    pub serial: u32,
    pub output: String,
}

/// A box in layout or surface coordinates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn intersects(&self, other: &Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

/// A window, as the shell sees it.
#[derive(Debug, Clone)]
pub struct Window {
    /// The same for as long as the window is open.
    pub id: u32,
    pub title: String,
    pub app_id: String,
    pub activated: bool,
    pub minimized: bool,
    pub fullscreen: bool,
    /// Higher for windows that had the focus more recently; 0 for one that
    /// has not had it since the shell started.
    pub last_active: u64,
    /// Its frame in layout coordinates, once the compositor has said.
    pub frame: Option<Rect>,
    /// How round its corners are in the layout, 0 while they are square.
    pub corners: i32,
    /// Tiled at an edge of its display.
    pub tiled: bool,
    /// Its identifier in ext-foreign-toplevel-list, to record it by.
    pub identifier: Option<String>,
    /// The icon it set for itself: a name from the icon theme, an image,
    /// both or neither.
    pub icon_name: Option<String>,
    pub icon_image: Option<Image>,
    /// How it looked when it was last minimized, or how it looks now when
    /// the compositor keeps minimized windows drawing.
    pub preview: Option<Image>,
    /// Asked to be raised without input from the user, and waits to be
    /// focused.
    pub attention: bool,
    /// The window it is a dialog of.
    pub parent: Option<u32>,
    /// The display whose workspaces it is among, and its workspace's name
    /// there.
    pub workspace: Option<(String, String)>,
}

struct Toplevel {
    window: Window,
    handle: ZwlrForeignToplevelHandleV1,
    frame_watch: Option<MeridianWindowBoxV1>,
    icon_watch: Option<MeridianWindowIconV1>,
    menu_watch: Option<MeridianAppMenuWindowV1>,
    pending_menu_bytes: Vec<u8>,
    menu_snapshot: Option<Arc<MenuSnapshot>>,
    pending_icon_name: Option<String>,
    pending_icon_image: Option<Image>,
    picture_buffers: Vec<(u32, Arc<PictureBuffer>)>,
    complete: bool,
}

struct PictureBuffer {
    fd: OwnedFd,
    width: i32,
    height: i32,
    fourcc: u32,
    modifier: u64,
    stride: u32,
    offset: u32,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    /// Where it is in the row, which they are shown in the order of.
    pub position: u32,
    pub active: bool,
    /// A window on it wants attention.
    pub urgent: bool,
    /// Another machine's display, streamed here.
    pub stream: bool,
    handle: ExtWorkspaceHandleV1,
    group: Option<ExtWorkspaceGroupHandleV1>,
}

impl Workspace {
    pub fn key(&self) -> &str {
        if self.id.is_empty() {
            &self.name
        } else {
            &self.id
        }
    }
}

impl PartialEq for Workspace {
    fn eq(&self, other: &Self) -> bool {
        self.handle == other.handle
    }
}

/// What changed since listeners last heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Windows came, went or changed.
    Windows,
    /// Windows moved, which changes nothing else about them.
    Moved,
    /// Minimized windows were pictured again, which changes nothing else
    /// about them.
    Pictures,
    Workspaces,
    /// Something else was copied, for [`Wayland::take_copied`].
    Copied,
    /// An exported application menu snapshot or open request arrived.
    AppMenu,
}

#[derive(Default)]
struct Changes {
    windows: bool,
    moved: bool,
    pictures: bool,
    workspaces: bool,
    copied: bool,
    app_menu: bool,
}

struct State {
    handle: QueueHandle<State>,
    display: meridian_toolkit::Display,
    boxes: Option<MeridianWindowBoxesV1>,
    icons: Option<MeridianWindowIconsV1>,
    app_menu_host: Option<MeridianAppMenuHostV1>,
    app_menu_outputs: HashMap<String, (WlOutput, MeridianAppMenuOutputV1)>,
    open_menu: Option<OpenMenuRequest>,
    toplevels: Vec<Toplevel>,
    workspaces: Vec<Workspace>,
    groups: Vec<(ExtWorkspaceGroupHandleV1, Vec<WlOutput>)>,
    next_id: u32,
    activations: u64,
    copied: Option<ExtDataControlOfferV1>,
    copied_taken: bool,
    popup: Option<Rect>,
    changes: Changes,
}

type Listener = Rc<dyn Fn(Change)>;

#[derive(Default)]
struct Awake {
    surface: Option<WlSurface>,
    wanted: bool,
    global_inhibitor: Option<MeridianIdleInhibitorV1>,
    inhibitor: Option<ZwpIdleInhibitorV1>,
    sleep_lock: Option<OwnedFd>,
    sleep_inhibiting: bool,
    sleep_generation: u64,
}

impl Awake {
    fn begin_sleep_inhibit(&mut self) -> Option<u64> {
        if !self.wanted || self.sleep_lock.is_some() || self.sleep_inhibiting {
            return None;
        }
        self.sleep_inhibiting = true;
        Some(self.sleep_generation)
    }

    fn finish_sleep_inhibit(&mut self, generation: u64, fd: Option<OwnedFd>) -> bool {
        self.sleep_inhibiting = false;
        if !self.wanted || generation != self.sleep_generation {
            return false;
        }
        if let Some(fd) = fd {
            self.sleep_lock = Some(fd);
            return true;
        }
        false
    }

    fn clear_sleep_inhibit(&mut self) {
        self.sleep_generation = self.sleep_generation.wrapping_add(1);
        self.sleep_inhibiting = false;
        self.sleep_lock = None;
    }
}

/// What [`Wayland::connect_changed`] gives to stop listening with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenerId(u64);

pub struct Wayland {
    connection: Connection,
    display: meridian_toolkit::Display,
    queue: RefCell<EventQueue<State>>,
    state: RefCell<State>,
    seat: Option<WlSeat>,
    awake: Rc<RefCell<Awake>>,
    manager: Option<ZwlrForeignToplevelManagerV1>,
    workspace_manager: Option<ExtWorkspaceManagerV1>,
    global_idle_inhibit: Option<MeridianIdleInhibitV1>,
    idle_inhibit: Option<ZwpIdleInhibitManagerV1>,
    clipboard: Option<Clipboard>,
    typist: Option<RefCell<meridian_typing::Typist>>,
    listeners: RefCell<Vec<(ListenerId, Listener)>>,
    next_listener: std::cell::Cell<u64>,
}

impl Wayland {
    /// Binds what the shell uses of the compositor on the connection of
    /// `display`; none when its globals cannot be listed.
    pub fn new(display: &meridian_toolkit::Display) -> Option<Rc<Self>> {
        let connection = display.connection().clone();
        let (globals, queue) = registry_queue_init::<State>(&connection)
            .inspect_err(|error| {
                tracing::warn!("cannot list the compositor's globals: {error}");
            })
            .ok()?;
        let handle = queue.handle();
        let state = State {
            handle: handle.clone(),
            display: display.clone(),
            boxes: globals.bind(&handle, 1..=6, ()).ok(),
            icons: globals.bind(&handle, 1..=4, ()).ok(),
            app_menu_host: globals.bind(&handle, 1..=1, ()).ok(),
            app_menu_outputs: HashMap::new(),
            open_menu: None,
            toplevels: Vec::new(),
            workspaces: Vec::new(),
            groups: Vec::new(),
            next_id: 1,
            activations: 0,
            copied: None,
            copied_taken: false,
            popup: None,
            changes: Changes::default(),
        };
        let seat = display.seat();
        let wayland = Rc::new(Self {
            display: display.clone(),
            awake: Rc::default(),
            manager: globals.bind(&handle, 1..=3, ()).ok(),
            workspace_manager: globals.bind(&handle, 1..=1, ()).ok(),
            global_idle_inhibit: globals.bind(&handle, 1..=1, ()).ok(),
            idle_inhibit: globals.bind(&handle, 1..=1, ()).ok(),
            clipboard: globals
                .bind(&handle, 1..=1, ())
                .ok()
                .zip(seat.as_ref())
                .map(|(manager, seat)| Clipboard::new(manager, seat, &handle)),
            typist: globals
                .bind::<ZwpVirtualKeyboardManagerV1, _, _>(&handle, 1..=1, ())
                .ok()
                .zip(seat.as_ref())
                .map(|(manager, seat)| {
                    let keyboard: ZwpVirtualKeyboardV1 =
                        manager.create_virtual_keyboard(seat, &handle, ());
                    RefCell::new(meridian_typing::Typist::new(keyboard))
                }),
            connection,
            queue: RefCell::new(queue),
            state: RefCell::new(state),
            seat,
            listeners: RefCell::default(),
            next_listener: std::cell::Cell::new(0),
        });
        wayland.flush();
        read_in_background(wayland.connection.clone());
        dispatch_as_events_come(&wayland);
        Some(wayland)
    }

    /// Whether the compositor lets the shell list and manage windows.
    pub fn manages_windows(&self) -> bool {
        self.manager.is_some()
    }

    pub fn has_workspaces(&self) -> bool {
        self.workspace_manager.is_some()
    }

    /// Runs `listener` after each batch of changes the compositor sends.
    pub fn connect_changed(&self, listener: impl Fn(Change) + 'static) -> ListenerId {
        let id = ListenerId(self.next_listener.get());
        self.next_listener.set(id.0 + 1);
        self.listeners.borrow_mut().push((id, Rc::new(listener)));
        id
    }

    pub fn disconnect(&self, id: ListenerId) {
        self.listeners.borrow_mut().retain(|(kept, _)| *kept != id);
    }

    /// Every window the compositor has described, oldest first.
    pub fn windows(&self) -> Vec<Window> {
        self.state
            .borrow()
            .toplevels
            .iter()
            .filter(|toplevel| toplevel.complete)
            .map(|toplevel| toplevel.window.clone())
            .collect()
    }

    /// Bounding box in layout coordinates of the open grabbing popup chain
    /// belonging to a toplevel window, if any.
    pub fn popup(&self) -> Option<Rect> {
        self.state.borrow().popup
    }

    pub fn window(&self, id: u32) -> Option<Window> {
        self.state
            .borrow()
            .toplevels
            .iter()
            .find(|toplevel| toplevel.complete && toplevel.window.id == id)
            .map(|toplevel| toplevel.window.clone())
    }

    /// Registers `meridian_app_menu_host_v1` output handles for exactly the
    /// connector names in `wanted`, destroying registrations for any other
    /// output or replaced `WlOutput` handle so affected windows stay in sync.
    pub fn sync_app_menu_outputs(&self, wanted: &HashSet<String>) {
        let mut state = self.state.borrow_mut();
        let Some(host) = state.app_menu_host.clone() else {
            return;
        };
        let handle = state.handle.clone();
        let changed = sync_output_registrations(
            &mut state.app_menu_outputs,
            wanted,
            |name| self.display.output(name),
            |output| host.register_output(output, &handle, ()),
            |reg| reg.destroy(),
        );
        drop(state);
        if changed {
            self.flush();
        }
    }

    /// Latest validated menu snapshot exported by window `id`, if any.
    pub fn window_menu(&self, id: u32) -> Option<Arc<MenuSnapshot>> {
        self.state
            .borrow()
            .toplevels
            .iter()
            .find(|toplevel| toplevel.window.id == id)
            .and_then(|toplevel| toplevel.menu_snapshot.clone())
    }

    /// Takes the pending app-delegated `open_menu` request, if any.
    pub fn take_open_menu(&self) -> Option<OpenMenuRequest> {
        self.state.borrow_mut().open_menu.take()
    }

    pub fn app_menu_about_to_show(&self, window_id: u32, item_id: u32, serial: u32) {
        self.with_menu_handle(window_id, |menu| menu.about_to_show(item_id, serial));
    }

    pub fn app_menu_activate(&self, window_id: u32, item_id: u32, serial: u32) {
        self.with_menu_handle(window_id, |menu| menu.activate(item_id, serial));
    }

    pub fn app_menu_opened(&self, window_id: u32, serial: u32) {
        self.with_menu_handle(window_id, |menu| menu.opened(serial));
    }

    pub fn app_menu_closed(&self, window_id: u32, serial: u32) {
        self.with_menu_handle(window_id, |menu| menu.closed(serial));
    }

    fn with_menu_handle(&self, id: u32, request: impl FnOnce(&MeridianAppMenuWindowV1)) {
        let state = self.state.borrow();
        if let Some(menu) = state
            .toplevels
            .iter()
            .find(|toplevel| toplevel.window.id == id)
            .and_then(|toplevel| toplevel.menu_watch.as_ref())
        {
            request(menu);
        }
        drop(state);
        self.flush();
    }

    pub fn activate(&self, id: u32) {
        if let Some(seat) = &self.seat {
            self.with_handle(id, |handle| handle.activate(seat));
        }
    }

    pub fn close(&self, id: u32) {
        self.with_handle(id, ZwlrForeignToplevelHandleV1::close);
    }

    pub fn force_close(&self, id: u32) {
        let Some(identifier) = self.window(id).and_then(|window| window.identifier) else {
            tracing::warn!("window {id} has no compositor identifier to force-close");
            return;
        };
        let words = force_close_words(&identifier);
        meridian_control::tell_words(&[words[0].as_str(), words[1].as_str(), words[2].as_str()]);
    }

    /// Where the window is shown on one of the shell's surfaces, which is
    /// where it minimizes to.
    pub fn set_rectangle(&self, id: u32, surface: &WlSurface, rect: Rect) {
        self.with_handle(id, |handle| {
            handle.set_rectangle(surface, rect.x, rect.y, rect.width, rect.height);
        });
    }

    fn with_handle(&self, id: u32, request: impl FnOnce(&ZwlrForeignToplevelHandleV1)) {
        let state = self.state.borrow();
        if let Some(toplevel) = state
            .toplevels
            .iter()
            .find(|toplevel| toplevel.window.id == id)
        {
            request(&toplevel.handle);
        }
        drop(state);
        self.flush();
    }

    /// The workspaces of the display plugged in at `connector`, in their
    /// order; of the first display only when no connector is named.
    pub fn workspaces_on(&self, connector: Option<&str>) -> Vec<Workspace> {
        let output = connector.and_then(|connector| self.display.output(connector));
        let state = self.state.borrow();
        let group = select_workspace_group(&state.groups, output.as_ref(), connector.is_some())
            .map(|index| &state.groups[index].0);
        let Some(group) = group else {
            return Vec::new();
        };
        let mut workspaces: Vec<Workspace> = state
            .workspaces
            .iter()
            .filter(|workspace| workspace.group.as_ref() == Some(group))
            .cloned()
            .collect();
        workspaces.sort_by_key(|workspace| workspace.position);
        workspaces
    }

    /// Active `(connector, workspace_name)` pairs across all displays.
    pub fn active_workspaces(&self) -> HashSet<(String, String)> {
        let state = self.state.borrow();
        collect_active_workspaces(
            &state.groups,
            state.workspaces.iter().filter_map(|workspace| {
                workspace
                    .group
                    .as_ref()
                    .map(|group| (group, workspace.name.as_str(), workspace.active))
            }),
            |output| self.display.output_name(output),
        )
    }

    pub fn activate_workspace(&self, workspace: &Workspace) {
        if let Some(manager) = &self.workspace_manager {
            workspace.handle.activate();
            manager.commit();
            self.flush();
        }
    }

    /// Keeps the session from going idle or suspending while `awake`,
    /// holding a session-wide compositor inhibitor (falling back to a
    /// surface-bound inhibitor if unavailable) and a logind sleep block lock.
    pub fn keep_awake(&self, awake: bool) {
        self.awake.borrow_mut().wanted = awake;
        self.inhibit_idle();
    }

    /// Whether the session is kept from going idle.
    pub fn kept_awake(&self) -> bool {
        self.awake.borrow().wanted
    }

    /// Takes `surface` as the one the shell always shows, while it is
    /// shown, for the fallback surface-bound idle inhibitor.
    pub fn always_shows(&self, surface: Option<WlSurface>) {
        let mut awake = self.awake.borrow_mut();
        if awake.surface == surface {
            return;
        }
        awake.surface = surface;
        if let Some(inhibitor) = awake.inhibitor.take() {
            inhibitor.destroy();
        }
        drop(awake);
        self.inhibit_idle();
    }

    /// Maintains the compositor idle inhibitor and logind sleep block lock
    /// while wanted, and releases both otherwise.
    fn inhibit_idle(&self) {
        let sleep_generation = {
            let mut awake = self.awake.borrow_mut();
            if awake.wanted {
                if let Some(manager) = &self.global_idle_inhibit {
                    if awake.global_inhibitor.is_none() {
                        let handle = self.state.borrow().handle.clone();
                        awake.global_inhibitor = Some(manager.inhibit(&handle, ()));
                    }
                } else if let (Some(surface), Some(manager)) = (&awake.surface, &self.idle_inhibit)
                    && awake.inhibitor.is_none()
                {
                    let handle = self.state.borrow().handle.clone();
                    awake.inhibitor = Some(manager.create_inhibitor(surface, &handle, ()));
                }
                awake.begin_sleep_inhibit()
            } else {
                if let Some(inhibitor) = awake.global_inhibitor.take() {
                    inhibitor.destroy();
                }
                if let Some(inhibitor) = awake.inhibitor.take() {
                    inhibitor.destroy();
                }
                awake.clear_sleep_inhibit();
                None
            }
        };
        if let Some(generation) = sleep_generation {
            let awake = Rc::downgrade(&self.awake);
            meridian_loop::spawn(async move {
                let held = crate::session::inhibit("sleep", &tr!("keep-awake")).await;
                let Some(awake) = awake.upgrade() else {
                    return;
                };
                let fd = match held {
                    Ok(fd) => Some(fd),
                    Err(error) => {
                        tracing::warn!("keep awake could not inhibit sleep: {error}");
                        None
                    }
                };
                awake.borrow_mut().finish_sleep_inhibit(generation, fd);
            });
        }
        self.flush();
    }

    pub fn can_inhibit_idle(&self) -> bool {
        self.global_idle_inhibit.is_some() || self.idle_inhibit.is_some()
    }

    /// Done once what the compositor sent before now is dispatched, for
    /// what comes from it another way, such as an action over the bus.
    pub fn caught_up(&self) -> impl Future<Output = ()> + use<> {
        let caught_up = Arc::new(Mutex::new(CaughtUp::default()));
        self.connection
            .display()
            .sync(&self.state.borrow().handle, Arc::clone(&caught_up));
        self.flush();
        futures_util::future::poll_fn(move |context| {
            let mut caught_up = caught_up
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if caught_up.done {
                return Poll::Ready(());
            }
            caught_up.waker = Some(context.waker().clone());
            Poll::Pending
        })
    }

    /// Sends what was asked of the compositor.
    pub fn flush(&self) {
        if let Err(error) = self.connection.flush() {
            tracing::warn!("cannot reach the compositor: {error}");
        }
    }

    fn announce(&self) {
        let changes = std::mem::take(&mut self.state.borrow_mut().changes);
        let listeners: Vec<Listener> = self
            .listeners
            .borrow()
            .iter()
            .map(|(_, listener)| Rc::clone(listener))
            .collect();
        for (changed, change) in [
            (changes.windows, Change::Windows),
            (changes.moved, Change::Moved),
            (changes.pictures, Change::Pictures),
            (changes.workspaces, Change::Workspaces),
            (changes.copied, Change::Copied),
            (changes.app_menu, Change::AppMenu),
        ] {
            if changed {
                for listener in &listeners {
                    listener(change);
                }
            }
        }
    }
}

/// Takes part in every read of the socket, so that events for this queue
/// are moved on to it whoever read them.
fn read_in_background(connection: Connection) {
    let reading = thread::Builder::new()
        .name("wayland".to_owned())
        .spawn(move || {
            loop {
                let Some(guard) = connection.prepare_read() else {
                    // Another reader left events here already.
                    if connection.backend().dispatch_inner_queue().is_err() {
                        return;
                    }
                    continue;
                };
                let fd = guard.connection_fd();
                let mut fds = [rustix::event::PollFd::new(
                    &fd,
                    rustix::event::PollFlags::IN,
                )];
                match rustix::event::poll(&mut fds, None) {
                    Ok(_) => {}
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(_) => return,
                }
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(error))
                        if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return,
                }
            }
        });
    if let Err(error) = reading {
        tracing::error!("cannot read from the compositor: {error}");
    }
}

fn dispatch_as_events_come(wayland: &Rc<Wayland>) {
    let weak: Weak<Wayland> = Rc::downgrade(wayland);
    meridian_loop::spawn(futures_util::future::poll_fn(move |context| {
        let Some(wayland) = weak.upgrade() else {
            return Poll::Ready(());
        };
        let polled = {
            let mut queue = wayland.queue.borrow_mut();
            let mut state = wayland.state.borrow_mut();
            queue.poll_dispatch_pending(context, &mut state)
        };
        // What the handlers asked for in answer goes out at once: nothing
        // else on the connection may write for a while.
        wayland.flush();
        wayland.announce();
        match polled {
            Poll::Ready(Err(error)) => {
                tracing::error!("lost the compositor: {error}");
                Poll::Ready(())
            }
            _ => Poll::Pending,
        }
    }));
}

impl Drop for Wayland {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        for (_, (_, reg)) in state.app_menu_outputs.drain() {
            reg.destroy();
        }
        if let Some(offer) = state.copied.take() {
            offer.destroy();
        }
        drop(state);
        let mut awake = self.awake.borrow_mut();
        if let Some(inhibitor) = awake.global_inhibitor.take() {
            inhibitor.destroy();
        }
        if let Some(inhibitor) = awake.inhibitor.take() {
            inhibitor.destroy();
        }
        awake.clear_sleep_inhibit();
        drop(awake);
        self.flush();
    }
}

fn select_workspace_group<G, O: PartialEq>(
    groups: &[(G, Vec<O>)],
    output: Option<&O>,
    named: bool,
) -> Option<usize> {
    if named {
        output.and_then(|output| {
            groups
                .iter()
                .position(|(_, outputs)| outputs.contains(output))
        })
    } else {
        (!groups.is_empty()).then_some(0)
    }
}

fn collect_active_workspaces<'a, G: PartialEq + 'a, O>(
    groups: &[(G, Vec<O>)],
    workspaces: impl IntoIterator<Item = (&'a G, &'a str, bool)>,
    output_name: impl Fn(&O) -> Option<String>,
) -> HashSet<(String, String)> {
    let mut active = HashSet::new();
    for (group, name, is_active) in workspaces {
        if !is_active || name.is_empty() {
            continue;
        }
        let Some((_, outputs)) = groups.iter().find(|(kept, _)| kept == group) else {
            continue;
        };
        for output in outputs {
            if let Some(connector) = output_name(output) {
                active.insert((connector, name.to_owned()));
            }
        }
    }
    active
}

fn force_close_words(identifier: &str) -> [String; 3] {
    [
        "window".to_owned(),
        "kill".to_owned(),
        format!("identifier:{identifier}"),
    ]
}

fn sync_output_registrations<O: PartialEq, R>(
    registrations: &mut HashMap<String, (O, R)>,
    wanted: &HashSet<String>,
    lookup: impl Fn(&str) -> Option<O>,
    mut register: impl FnMut(&O) -> R,
    mut destroy: impl FnMut(R),
) -> bool {
    let remove: Vec<String> = registrations
        .keys()
        .filter(|name| !wanted.contains(*name))
        .cloned()
        .collect();
    let mut changed = !remove.is_empty();
    for name in remove {
        if let Some((_, reg)) = registrations.remove(&name) {
            destroy(reg);
        }
    }
    for name in wanted {
        let Some(output) = lookup(name) else {
            if let Some((_, reg)) = registrations.remove(name) {
                destroy(reg);
                changed = true;
            }
            continue;
        };
        if registrations
            .get(name)
            .is_some_and(|(current, _)| *current == output)
        {
            continue;
        }
        if let Some((_, stale)) = registrations.remove(name) {
            destroy(stale);
        }
        let reg = register(&output);
        registrations.insert(name.clone(), (output, reg));
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests;
