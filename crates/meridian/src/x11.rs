//! X11 apps, through Xwayland, which Meridian runs and is the window manager
//! of. Meridian holds the display and its sockets for the session and starts
//! Xwayland on them when an X11 client first connects; Xwayland ends by
//! itself a while after its last client, and the next starts it again. X11
//! windows are Meridian's windows; their menus and tooltips are drawn over
//! them where they put themselves.
//!
//! X11 apps scale themselves: Xwayland draws at the largest output's scale,
//! told to them as Xft/DPI, and Meridian shows its buffers pixel for pixel.

mod events;

use std::{
    collections::HashMap,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, channel, generic::Generic,
};
use tracing::{info, warn};
use wayland_server::{Client, Resource, protocol::wl_surface::WlSurface};
use x11rb::protocol::xproto::Window as XWindow;

use crate::{
    control::Image,
    geometry::{Logical, Point},
    outputs::Output,
    render::SurfaceHit,
    scene,
    settings::Desktop,
    shell::output_area,
    state::{ClientState, Shell, State},
    window::Window,
    xwayland::{
        Shared, X11Window,
        server::{self, Authority, Display, Readiness, Server},
        wm::{self, Asked, Selection, Setting, WindowType},
    },
};

const DPI: f64 = 96.0;
/// How long Xwayland runs for before it is started again when it ends. No
/// longer than it stays idle, so one that ended for having no clients left
/// is never taken for one that fails.
const RESTARTED_AFTER: Duration = server::IDLE;

/// The X11 display Meridian holds for the session, `DISPLAY` naming it.
pub struct X11Display {
    display: Display,
    sockets: Vec<OwnedFd>,
    authority: Authority,
    waiting: Vec<RegistrationToken>,
}

impl X11Display {
    /// The display's name, as `DISPLAY` has it.
    pub fn name(&self) -> String {
        self.display.name()
    }

    /// The Xauthority file holding its cookie, as `XAUTHORITY` names it.
    pub fn authority(&self) -> &Path {
        self.authority.path()
    }
}

struct XwaylandWatch {
    client: Client,
    starting: Option<RegistrationToken>,
    spawning: RegistrationToken,
    spawn_tx: calloop::channel::Sender<std::io::Result<crate::spawner::Started>>,
}

pub struct Xwayland {
    server: Server,
    client: Client,
    shared: Rc<Shared>,
    spawning: Option<RegistrationToken>,
    starting: Option<RegistrationToken>,
    hearing: Option<RegistrationToken>,
    windows: HashMap<XWindow, X11Window>,
    surfaces_by_serial: HashMap<u64, WlSurface>,
    windows_by_serial: HashMap<u64, XWindow>,
    last_serial: u64,
    started: Instant,
    /// The icon each X11 window set itself, as Wine gives a program's
    /// windows the one in its executable.
    pub icons: HashMap<XWindow, Arc<Image>>,
}

impl Xwayland {
    fn new(
        server: Server,
        client: Client,
        shared: Rc<Shared>,
        spawning: Option<RegistrationToken>,
        starting: Option<RegistrationToken>,
    ) -> Self {
        Self {
            server,
            client,
            shared,
            spawning,
            starting,
            hearing: None,
            windows: HashMap::new(),
            surfaces_by_serial: HashMap::new(),
            windows_by_serial: HashMap::new(),
            last_serial: 0,
            started: Instant::now(),
            icons: HashMap::new(),
        }
    }
}

impl State {
    /// Takes a free X11 display and makes its cookie, both named in the
    /// environment of what is started from now on, for Xwayland to start on
    /// once a client connects.
    pub fn open_x11(&mut self) {
        let (display, sockets) = match Display::take(None) {
            Ok(taken) => taken,
            Err(error) => {
                warn!("no X11 apps: {error}");
                return;
            }
        };
        let runtime = self
            .environment
            .iter()
            .rev()
            .find(|(name, _)| name == "XDG_RUNTIME_DIR")
            .map(|(_, runtime)| runtime.clone())
            .or_else(|| meridian_dirs::runtime_dir().map(Into::into));
        let Some(runtime) = runtime else {
            warn!("no X11 apps: no runtime directory for the display's cookie");
            return;
        };
        let authority =
            match Authority::write(&Path::new(&runtime).join("meridian"), display.number) {
                Ok(authority) => authority,
                Err(error) => {
                    warn!("no X11 apps: the display's cookie is not written: {error}");
                    return;
                }
            };
        self.environment
            .push(("DISPLAY".into(), display.name().into()));
        self.environment
            .push(("XAUTHORITY".into(), authority.path().into()));
        self.runtime.x11_display = Some(X11Display {
            display,
            sockets,
            authority,
            waiting: Vec::new(),
        });
        self.wait_for_x11();
    }

    fn wait_for_x11(&mut self) {
        let Some(held) = &mut self.runtime.x11_display else {
            return;
        };
        held.waiting = watch_x11_sockets(&self.loop_handle, &held.sockets, |state| {
            state.loop_handle.insert_idle(State::start_xwayland);
        });
    }

    fn close_x11(&mut self) {
        if let Some(held) = self.runtime.x11_display.take() {
            for token in held.waiting {
                self.loop_handle.remove(token);
            }
        }
    }

    fn start_xwayland(&mut self) {
        let Some(held) = &mut self.runtime.x11_display else {
            return;
        };
        if self.runtime.x11.is_some() {
            return;
        }
        for token in held.waiting.drain(..) {
            self.loop_handle.remove(token);
        }
        let prepared = Server::prepare(&held.display, &held.sockets, &held.authority).map(
            |(program, mut server, wayland)| {
                let watched = server.take_ready_fd();
                (program, server, wayland, watched)
            },
        );
        let (program, server, wayland, watched) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                warn!("no X11 apps: Xwayland does not start: {error}");
                self.close_x11();
                return;
            }
        };
        let Some(watch) = self.watch_xwayland_start(wayland, watched) else {
            self.close_x11();
            return;
        };
        let spawn_tx = watch.spawn_tx;
        self.runtime.x11 = Some(Xwayland::new(
            server,
            watch.client,
            Rc::new(Shared::new()),
            Some(watch.spawning),
            watch.starting,
        ));
        self.sync_x11_scale(false);
        crate::spawner::dispatch(self.runtime.spawner.as_ref(), program, move |result| {
            let _ = spawn_tx.send(result);
        });
    }

    fn watch_xwayland_start(
        &mut self,
        wayland: std::os::unix::net::UnixStream,
        watched: Option<std::os::fd::OwnedFd>,
    ) -> Option<XwaylandWatch> {
        let data = ClientState {
            xwayland: true,
            ..ClientState::default()
        };
        let client = self
            .display
            .insert_client(wayland, Arc::new(data))
            .inspect_err(|error| {
                warn!("no X11 apps: Xwayland is not taken as a client: {error}");
            })
            .ok()?;
        let starting = watched
            .map(|fd| {
                self.loop_handle.insert_source(
                    Generic::new(fd, Interest::READ, Mode::Level),
                    |_, fd, state| Ok(state.xwayland_readiness(fd.as_fd())),
                )
            })
            .transpose()
            .inspect_err(|error| warn!("no X11 apps: {error}"))
            .ok()?;
        let (spawn_tx, spawn_rx) =
            calloop::channel::channel::<std::io::Result<crate::spawner::Started>>();
        let spawning = match self
            .loop_handle
            .insert_source(spawn_rx, |event, (), state| {
                if let calloop::channel::Event::Msg(result) = event {
                    state.xwayland_spawned(result);
                }
            }) {
            Ok(token) => token,
            Err(error) => {
                if let Some(token) = starting {
                    self.loop_handle.remove(token);
                }
                warn!("no X11 apps: {error}");
                return None;
            }
        };
        Some(XwaylandWatch {
            client,
            starting,
            spawning,
            spawn_tx,
        })
    }

    fn xwayland_spawned(&mut self, result: std::io::Result<crate::spawner::Started>) {
        match result {
            Ok(started) => {
                let Some(x11) = &mut self.runtime.x11 else {
                    Server::terminate(started);
                    return;
                };
                if let Some(token) = x11.spawning.take() {
                    self.loop_handle.remove(token);
                }
                let pid = started.pid;
                x11.server.attach(started);
                if self.runtime.priority.is_some() {
                    self.place_xwayland_in_scope(pid);
                }
            }
            Err(error) => {
                warn!("no X11 apps: Xwayland does not start: {error}");
                if let Some(x11) = self.runtime.x11.take() {
                    for token in [x11.spawning, x11.starting, x11.hearing]
                        .into_iter()
                        .flatten()
                    {
                        self.loop_handle.remove(token);
                    }
                }
                self.close_x11();
            }
        }
    }

    fn place_xwayland_in_scope(&self, pid: u32) {
        let address =
            crate::session::bus_address(&self.environment, crate::session::BusType::Session);
        if let Err(error) = std::thread::Builder::new()
            .name("xwayland-scope".to_owned())
            .spawn(move || {
                if let Some(bus) = crate::session::bus(address.as_deref()) {
                    crate::session::put_in_slice_scope(
                        &bus,
                        "session.slice",
                        &format!("meridian-xwayland-{pid}.scope"),
                        pid,
                    );
                }
            })
        {
            warn!("cannot place Xwayland in scope: {error}");
        }
    }

    fn xwayland_readiness(&mut self, ready: BorrowedFd<'_>) -> PostAction {
        let Some(x11) = &mut self.runtime.x11 else {
            return PostAction::Remove;
        };
        match x11.server.readiness(ready) {
            Readiness::Waiting => PostAction::Continue,
            Readiness::Ready(stream) => {
                x11.starting = None;
                self.xwayland_ready(stream);
                PostAction::Remove
            }
            Readiness::Failed => {
                warn!("no X11 apps: Xwayland ended as it started");
                x11.starting = None;
                self.runtime.x11 = None;
                self.close_x11();
                PostAction::Remove
            }
        }
    }

    fn xwayland_ready(&mut self, stream: std::os::unix::net::UnixStream) {
        let (told, heard) = channel::channel();
        let hearing = self
            .loop_handle
            .insert_source(heard, |event, (), state: &mut State| {
                if let channel::Event::Msg(heard) = event {
                    state.heard_from_x11(heard);
                }
            });
        let Some(x11) = &mut self.runtime.x11 else {
            return;
        };
        let hearing = match hearing {
            Ok(hearing) => hearing,
            Err(error) => {
                warn!("no X11 apps: {error}");
                return;
            }
        };
        x11.hearing = Some(hearing);
        let scale = x11.shared.scale();
        let mut first = vec![xsettings(scale, &self.shell.desktop)];
        // What was copied before it ran.
        for selection in [Selection::Clipboard, Selection::Primary] {
            if let Some(mime_types) = self.protocols.selections.client_mime_types(selection) {
                first.push(Asked::Own {
                    selection,
                    mime_types: Some(mime_types),
                });
            }
        }
        let link = match wm::start(stream, first, told) {
            Ok(link) => link,
            Err(error) => {
                warn!("no X11 apps: cannot manage Xwayland's windows: {error}");
                return;
            }
        };
        x11.shared.connect(link);
        if let Some(held) = &self.runtime.x11_display {
            info!("X11 apps on {}", held.name());
        }
        self.request_x11_cursor();
        let focused = self.keyboard_focus();
        self.focus_x11(focused.as_ref());
    }

    pub(crate) fn tell_x11(&mut self) {
        self.sync_x11_scale(true);
        for window in &self.shell.windows {
            window.tell_place();
        }
    }

    fn sync_x11_scale(&mut self, request_cursor: bool) {
        let scale = self
            .shell
            .outputs
            .iter()
            .map(Output::current_scale)
            .fold(1.0, f64::max);
        let Some(x11) = &mut self.runtime.x11 else {
            return;
        };
        if x11.shared.scale().total_cmp(&scale).is_eq() {
            return;
        }
        // Windows keep their place in the layout, their size in the
        // server's pixels following the scale.
        let places: Vec<_> = x11
            .windows
            .values()
            .filter(|window| !window.is_override_redirect())
            .map(|window| (window.clone(), window.last_configure()))
            .collect();
        x11.shared.set_scale(scale);
        for (window, place) in places {
            window.keep_place(place);
        }
        if let Some(data) = x11.client.get_data::<ClientState>() {
            data.compositor.set_client_scale(scale);
        }
        // Outputs are told anew at the scale their X11 server sees them.
        for output in &self.shell.outputs {
            output.change_current_state(None, None, None, None);
        }
        if request_cursor && x11.hearing.is_some() {
            self.shell.cursor.request_x11_default(scale);
        }
        x11.shared.ask(xsettings(scale, &self.shell.desktop));
        for window in &self.shell.windows {
            if window.x11().is_some() {
                window.configure_anyway();
            }
        }
    }

    pub(crate) fn tell_x11_look(&mut self) {
        if let Some(x11) = &self.runtime.x11 {
            let scale = x11.shared.scale();
            x11.shared.ask(xsettings(scale, &self.shell.desktop));
            if x11.hearing.is_some() {
                self.shell.cursor.request_x11_default_if_changed(scale);
            }
        }
    }

    pub(crate) fn request_x11_cursor(&mut self) {
        if let Some(x11) = &self.runtime.x11 {
            self.shell.cursor.request_x11_default(x11.shared.scale());
        }
    }

    pub(crate) fn apply_x11_cursor(&self, asked: Asked) {
        if let Some(x11) = &self.runtime.x11 {
            x11.shared.ask(asked);
        }
    }

    #[cfg(test)]
    pub(crate) fn install_test_x11(
        &mut self,
    ) -> (
        std::sync::mpsc::Receiver<Asked>,
        std::os::unix::net::UnixStream,
    ) {
        let (server_end, client_end) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let client = self
            .display
            .insert_client(
                server_end,
                Arc::new(ClientState {
                    xwayland: true,
                    ..ClientState::default()
                }),
            )
            .expect("xwayland client");
        let (link, asked_rx) = wm::Link::test_pair();
        let shared = Rc::new(Shared::new());
        shared.connect(link);
        self.runtime.x11 = Some(Xwayland::new(Server::empty(), client, shared, None, None));
        (asked_rx, client_end)
    }

    pub(crate) fn focus_x11(&mut self, focused: Option<&WlSurface>) {
        let window = focused
            .and_then(|surface| self.shell.window_by_surface(surface))
            .and_then(Window::x11)
            .map(X11Window::window_id);
        if let Some(x11) = &self.runtime.x11 {
            x11.shared.ask(Asked::Focus(window));
        }
    }

    pub(crate) fn app_pid(&self, window: &Window) -> Option<i32> {
        if let Some(x11) = window.x11() {
            return x11.pid();
        }
        let client = window.wl_surface().client()?;
        Some(client.get_credentials(&self.display).ok()?.pid)
    }

    pub(crate) fn xwayland_pid(&self) -> Option<i32> {
        let x11 = self.runtime.x11.as_ref()?;
        Some(x11.client.get_credentials(&self.display).ok()?.pid)
    }

    pub(crate) fn tell_x11_menus_drawn(&mut self, taking: &[Output]) {
        if self.runtime.x11.is_none() {
            return;
        }
        for output in taking {
            let area = output_area(output);
            let menus: Vec<WlSurface> = self
                .shell
                .x11_menus
                .iter()
                .filter(|menu| menu_on_output(area, menu.last_configure()))
                .filter_map(X11Window::wl_surface)
                .collect();
            if menus.is_empty() {
                continue;
            }
            let time = self.callback_time(output);
            for menu in &menus {
                scene::frame_done(menu, time);
            }
        }
    }

    fn xwayland_ended(&mut self) {
        let Some(x11) = self.runtime.x11.take() else {
            return;
        };
        let soon = x11.started.elapsed() < RESTARTED_AFTER;
        for token in [x11.spawning, x11.starting, x11.hearing]
            .into_iter()
            .flatten()
        {
            self.loop_handle.remove(token);
        }
        self.shell.x11_menus.clear();
        self.shell.cursor.invalidate_x11();
        drop(x11);
        // What its apps copied and dragged went with them.
        for selection in [Selection::Clipboard, Selection::Primary] {
            self.x11_clear_selection(selection);
        }
        self.x11_drag_gone();
        self.x11_drag_target_gone();
        if soon {
            warn!("no X11 apps: Xwayland ended soon after it started");
            self.close_x11();
            return;
        }
        info!("Xwayland ended; the next X11 client starts it again");
        self.wait_for_x11();
    }

    pub(crate) fn offer_selection_to_x11(
        &mut self,
        selection: Selection,
        mime_types: Option<Vec<String>>,
    ) {
        if let Some(x11) = &self.runtime.x11 {
            x11.shared.ask(Asked::Own {
                selection,
                mime_types,
            });
        }
    }

    pub(crate) fn x11_shared(&self) -> Option<Rc<Shared>> {
        self.runtime.x11.as_ref().map(|x11| Rc::clone(&x11.shared))
    }

    pub(crate) fn x11_window_of_surface(
        &self,
        surface: &WlSurface,
    ) -> Option<(XWindow, Rc<Shared>)> {
        let x11 = self.runtime.x11.as_ref()?;
        let window = x11
            .windows
            .values()
            .find(|window| window.wl_surface().as_ref() == Some(surface))?;
        Some((window.window_id(), Rc::clone(&x11.shared)))
    }

    pub(crate) fn x11_root_point(&self, point: Point<f64, Logical>) -> Option<(i16, i16)> {
        let scale = self.runtime.x11.as_ref()?.shared.scale();
        let at = |value: f64| {
            let value = (value * scale)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX));
            value as i16
        };
        Some((at(point.x), at(point.y)))
    }

    pub(crate) fn read_x11_selection(
        &mut self,
        selection: Selection,
        mime_type: String,
        fd: OwnedFd,
    ) {
        if let Some(x11) = &self.runtime.x11 {
            x11.shared.ask(Asked::Read {
                selection,
                mime_type,
                fd,
            });
        }
    }
}

impl Shell {
    /// The X11 menu or tooltip at `point`, topmost first. A dragged icon
    /// is never there, so what is under it gets the drop.
    pub fn x11_menu_under(&self, point: Point<f64, Logical>) -> Option<SurfaceHit> {
        self.x11_menus
            .iter()
            .rev()
            .filter(|menu| menu.window_type() != Some(WindowType::Dnd))
            .find_map(|menu| {
                let at = menu.last_configure().loc;
                let (surface, origin) = scene::under(&menu.wl_surface()?, point, at)?;
                Some((surface, origin.to_f64()))
            })
    }
}

fn xsettings(scale: f64, desktop: &Desktop) -> Asked {
    use meridian_config::groups::{Antialiasing, Hinting};
    let look = &desktop.look;
    let toolkits = look.toolkits.as_ref();
    let text_scaling = toolkits.map_or(1.0, |toolkits| toolkits.text_scaling);
    // GTK scales its windows by a whole number only, and its text by the
    // rest.
    let whole = scale.floor().max(1.0);
    let dpi = |dpi: f64| Setting::from((dpi * text_scaling * 1024.0).round() as i32);
    let mut settings = vec![
        ("Xft/DPI", dpi(DPI * scale)),
        ("Gdk/WindowScalingFactor", Setting::from(whole as i32)),
        ("Gdk/UnscaledDPI", dpi(DPI * scale / whole)),
        ("Gtk/EnableAnimations", desktop.animations.enabled.into()),
    ];
    if let Some(toolkits) = toolkits {
        let subpixel = toolkits.antialiasing == Antialiasing::Subpixel;
        settings.extend([
            ("Net/ThemeName", toolkits.theme.as_str().into()),
            ("Net/IconThemeName", look.icon_theme.as_str().into()),
            ("Gtk/FontName", toolkits.font.as_str().into()),
            (
                "Xft/Antialias",
                (toolkits.antialiasing != Antialiasing::None).into(),
            ),
            ("Xft/RGBA", if subpixel { "rgb" } else { "none" }.into()),
            ("Xft/Hinting", (toolkits.hinting != Hinting::None).into()),
            (
                "Xft/HintStyle",
                format!("hint{}", toolkits.hinting.name()).as_str().into(),
            ),
            ("Net/SoundThemeName", toolkits.sound_theme.as_str().into()),
            ("Net/EnableEventSounds", toolkits.event_sounds.into()),
            (
                "Gtk/DecorationLayout",
                toolkits.button_layout.as_str().into(),
            ),
        ]);
    }
    if !look.cursor_theme.is_empty() {
        // In the server's pixels, as the root window's cursor is.
        let size = (f64::from(look.cursor_size) * scale).round() as i32;
        settings.extend([
            ("Gtk/CursorThemeName", look.cursor_theme.as_str().into()),
            ("Gtk/CursorThemeSize", size.into()),
        ]);
    }
    Asked::Settings(
        settings
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn watch_x11_sockets<T: 'static>(
    handle: &LoopHandle<'static, T>,
    sockets: &[OwnedFd],
    on_connect: fn(&mut T),
) -> Vec<RegistrationToken> {
    let mut waiting = Vec::new();
    for socket in sockets {
        let watched = socket.try_clone().and_then(|socket| {
            handle
                .insert_source(
                    Generic::new(socket, Interest::READ, Mode::Level),
                    move |_, _, state| {
                        on_connect(state);
                        Ok(PostAction::Remove)
                    },
                )
                .map_err(|error| error.error.into())
        });
        match watched {
            Ok(token) => waiting.push(token),
            Err(error) => warn!("X11 clients are not heard: {error}"),
        }
    }
    waiting
}

fn menu_on_output(
    area: crate::geometry::Rectangle<i32, Logical>,
    menu: crate::geometry::Rectangle<i32, Logical>,
) -> bool {
    area.overlaps(menu)
}

#[cfg(test)]
mod tests;
