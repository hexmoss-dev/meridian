use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::GlobalListContents,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_keyboard::WlKeyboard,
        wl_pointer::WlPointer,
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::WlTouch,
    },
};
use wayland_protocols::{
    wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
    },
    wp::pointer_constraints::zv1::client::{
        zwp_locked_pointer_v1::ZwpLockedPointerV1,
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    wp::text_input::zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
        zwp_text_input_v3::{ContentPurpose, ZwpTextInputV3},
    },
    xdg::activation::v1::client::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    },
    xdg::decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
    },
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
    xdg::system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
    xdg::toplevel_icon::v1::client::{
        xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        xdg_toplevel_icon_v1::XdgToplevelIconV1,
    },
};

use super::{
    seat::{Input, Typed},
    surface::{Area, Running, connect, ignore_events, painted, solid, speckled},
};
use crate::{Compositor, wait_until};

/// A window's size, where the compositor leaves it to the window.
const WINDOW_SIZE: (i32, i32) = (320, 240);
const DIALOG_SIZE: (i32, i32) = (200, 120);

/// A window of one color that keeps the input that reaches it, keeps the
/// session from going idle when asked, and closes when asked to.
pub struct Window {
    seat: WlSeat,
    holding: ZwpPointerConstraintsV1,
    relative: ZwpRelativePointerManagerV1,
    input: Arc<Mutex<Vec<Input>>>,
    typed: Arc<Mutex<Typed>>,
    canvas: Arc<Mutex<Canvas>>,
    ignore_close: Arc<AtomicBool>,
    shm: WlShm,
    surface: WlSurface,
    inhibit: ZwpIdleInhibitManagerV1,
    inhibitor: Mutex<Option<ZwpIdleInhibitorV1>>,
    icons: XdgToplevelIconManagerV1,
    bell: XdgSystemBellV1,
    activation: XdgActivationV1,
    toplevel: XdgToplevel,
    surfaces: WlCompositor,
    wm_base: XdgWmBase,
    handle: QueueHandle<WindowClient>,
    running: Running,
}

impl Window {
    /// Opens it, titled `title`, and waits until the compositor has it.
    pub fn open(compositor: &Compositor, title: &str) -> Self {
        Self::open_framed(compositor, title, false, None, false)
    }

    /// Opens it in a titlebar of the compositor's.
    pub fn open_decorated(compositor: &Compositor, title: &str) -> Self {
        Self::open_framed(compositor, title, true, None, false)
    }

    /// Opens it with a text field, which it takes into use as it gets the
    /// keyboard, for an input method to type into.
    pub fn open_with_text_field(compositor: &Compositor, title: &str) -> Self {
        Self::open_framed(
            compositor,
            title,
            false,
            Some(ContentPurpose::Normal),
            false,
        )
    }

    /// As [`Window::open_with_text_field`], the field a terminal's, as
    /// terminals mark theirs, and like theirs telling none of its text.
    pub fn open_with_terminal_field(compositor: &Compositor, title: &str) -> Self {
        Self::open_framed(
            compositor,
            title,
            false,
            Some(ContentPurpose::Terminal),
            false,
        )
    }

    /// As [`Window::open_with_text_field`], the field telling its text as
    /// browsers do: only as the input method's edits come, and then as it
    /// was before them.
    pub fn open_with_browser_field(compositor: &Compositor, title: &str) -> Self {
        Self::open_framed(compositor, title, false, Some(ContentPurpose::Normal), true)
    }

    fn open_framed(
        compositor: &Compositor,
        title: &str,
        decorated: bool,
        field: Option<ContentPurpose>,
        browser: bool,
    ) -> Self {
        let (connection, stream, globals, queue) = connect::<WindowClient>(compositor);
        let handle = queue.handle();
        let shm: WlShm = globals.bind(&handle, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&handle, 1..=6, ()).expect("xdg_wm_base");
        let surfaces: WlCompositor = globals.bind(&handle, 4..=6, ()).expect("wl_compositor");
        let surface = surfaces.create_surface(&handle, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &handle, ());
        let toplevel = xdg_surface.get_toplevel(&handle, ());
        toplevel.set_title(title.to_owned());
        toplevel.set_app_id(title.to_owned());
        let decoration = decorated.then(|| {
            let manager: ZxdgDecorationManagerV1 = globals
                .bind(&handle, 1..=1, ())
                .expect("zxdg_decoration_manager_v1");
            let decoration = manager.get_toplevel_decoration(&toplevel, &handle, ());
            decoration.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            decoration
        });
        surface.commit();
        let seat: WlSeat = globals.bind(&handle, 1..=9, ()).expect("wl_seat");
        let holding = globals
            .bind(&handle, 1..=1, ())
            .expect("zwp_pointer_constraints_v1");
        let relative = globals
            .bind(&handle, 1..=1, ())
            .expect("zwp_relative_pointer_manager_v1");
        let inhibit = globals
            .bind(&handle, 1..=1, ())
            .expect("zwp_idle_inhibit_manager_v1");
        let icons = globals
            .bind(&handle, 1..=1, ())
            .expect("xdg_toplevel_icon_manager_v1");
        let bell = globals
            .bind(&handle, 1..=1, ())
            .expect("xdg_system_bell_v1");
        let activation = globals.bind(&handle, 1..=1, ()).expect("xdg_activation_v1");
        let input = Arc::default();
        let typed = Arc::default();
        let text_inputs = field.map(|_| {
            globals
                .bind::<ZwpTextInputManagerV3, _, _>(&handle, 1..=1, ())
                .expect("zwp_text_input_manager_v3")
        });
        let canvas = Arc::new(Mutex::new(Canvas {
            size: WINDOW_SIZE,
            color: 0x3070B0,
        }));
        let ignore_close = Arc::new(AtomicBool::new(false));
        let client = WindowClient {
            surface: surface.clone(),
            shm: shm.clone(),
            canvas: Arc::clone(&canvas),
            ignore_close: Arc::clone(&ignore_close),
            input: Arc::clone(&input),
            typed: Arc::clone(&typed),
            keymap: None,
            modifiers: [0; 4],
            text_inputs,
            purpose: field.unwrap_or(ContentPurpose::Normal),
            browser,
            told: None,
            committing: None,
            deleting: 0,
            field: None,
            keyboard: None,
            pointer: None,
            touch: None,
            _wm_base: wm_base.clone(),
            xdg_surface,
            toplevel: toplevel.clone(),
            _decoration: decoration,
        };
        let running = Running::spawn(connection, stream, queue, client);
        running.flush();
        compositor.wait_window(title);
        Self {
            seat,
            holding,
            relative,
            input,
            typed,
            canvas,
            ignore_close,
            shm,
            surface,
            inhibit,
            inhibitor: Mutex::default(),
            icons,
            bell,
            activation,
            toplevel,
            surfaces,
            wm_base,
            handle,
            running,
        }
    }

    /// Opens a dialog over it titled `title`, with no app ID of its own as
    /// some toolkits' dialogs have, and waits until the compositor has it.
    pub fn open_dialog(&self, compositor: &Compositor, title: &str) {
        let surface = self.surfaces.create_surface(&self.handle, ());
        let xdg_surface = self
            .wm_base
            .get_xdg_surface(&surface, &self.handle, surface.clone());
        let toplevel = xdg_surface.get_toplevel(&self.handle, Dialog);
        toplevel.set_title(title.to_owned());
        toplevel.set_parent(Some(&self.toplevel));
        surface.commit();
        self.running.flush();
        compositor.wait_window(title);
    }

    /// Asks for the focus with a token for no input, as an app does by
    /// itself, which leaves it wanting attention.
    pub fn ask_focus(&self) {
        let token = self.activation.get_activation_token(
            &self.handle,
            (self.activation.clone(), self.surface.clone()),
        );
        token.set_surface(&self.surface);
        token.commit();
        self.running.flush();
    }

    /// Asks to come forward with `token`, as an app does with one another
    /// handed it.
    pub fn activate(&self, token: &str) {
        self.activation.activate(token.to_owned(), &self.surface);
        self.running.flush();
    }

    /// Rings the bell, as a terminal does for a program that rang it.
    pub fn ring_bell(&self) {
        self.bell.ring(Some(&self.surface));
        self.running.flush();
    }

    /// Everything that reached it so far.
    pub fn input(&self) -> Vec<Input> {
        self.input.lock().expect("the input heard").clone()
    }

    /// The text typed into it so far, by an input method into its field or
    /// as keys, read with the keymap it was given, at a cursor the arrows
    /// move; Backspace takes out the character before the cursor, and the
    /// word before it with Control.
    pub fn typed(&self) -> String {
        self.typed.lock().expect("the text typed").text.clone()
    }

    /// Waits until the text typed into it is `text`.
    #[track_caller]
    pub fn wait_typed(&self, text: &str) {
        wait_until(&format!("{text:?} typed into the window"), || {
            self.typed() == text
        });
    }

    /// The keys pressed on it so far, each by its keysym's name after the
    /// modifiers held for it: "Control+Shift+t".
    pub fn pressed(&self) -> Vec<String> {
        self.typed.lock().expect("the text typed").pressed.clone()
    }

    /// Waits until the keys pressed on it are `keys`.
    #[track_caller]
    pub fn wait_pressed(&self, keys: &[&str]) {
        wait_until(&format!("{keys:?} pressed on the window"), || {
            self.pressed() == keys
        });
    }

    /// The evdev codes of the keys pressed on it so far.
    pub fn keys(&self) -> Vec<u32> {
        self.input()
            .into_iter()
            .filter_map(|input| match input {
                Input::Key {
                    code,
                    pressed: true,
                } => Some(code),
                _ => None,
            })
            .collect()
    }

    /// Waits until the key with evdev code `code` was pressed on it.
    #[track_caller]
    pub fn wait_key(&self, code: u32) {
        wait_until(&format!("key {code} on the window"), || {
            self.keys().contains(&code)
        });
    }

    /// Paints it all in `color`, 0xRRGGBB.
    pub fn paint(&self, color: u32) {
        let mut canvas = self.canvas.lock().expect("the canvas");
        canvas.color = color;
        let (width, height) = canvas.size;
        self.show(
            &solid(&self.shm, canvas.size, color, &self.handle),
            (0, 0, width, height),
        );
    }

    /// Paints every pixel of it a color of its own, from `seed`.
    pub fn paint_speckled(&self, seed: u32) {
        let canvas = self.canvas.lock().expect("the canvas");
        let (width, height) = canvas.size;
        self.show(
            &speckled(&self.shm, canvas.size, seed, &self.handle),
            (0, 0, width, height),
        );
    }

    /// Paints `area` of it, x, y, width and height, in `color`, saying that
    /// nothing else changed. The rest keeps the color it was painted in.
    pub fn paint_area(&self, area: Area, color: u32) {
        let canvas = self.canvas.lock().expect("the canvas");
        let buffer = painted(
            &self.shm,
            canvas.size,
            canvas.color,
            Some((area, color)),
            &self.handle,
        );
        self.show(&buffer, area);
    }

    fn show(&self, buffer: &WlBuffer, (x, y, width, height): Area) {
        self.surface.attach(Some(buffer), 0, 0);
        self.surface.damage_buffer(x, y, width, height);
        self.surface.commit();
        self.running.flush();
    }

    /// Gives it an icon of its own: a square of `color`, 0xRRGGBB.
    pub fn set_icon(&self, color: u32) {
        let icon = self.icons.create_icon(&self.handle, ());
        icon.add_buffer(&solid(&self.shm, (16, 16), color, &self.handle), 1);
        self.icons.set_icon(&self.toplevel, Some(&icon));
        icon.destroy();
        self.surface.commit();
        self.running.flush();
    }

    /// Asks to hold the pointer where it is, as a game does, and to hear how it
    /// moves.
    pub fn lock_pointer(&self) {
        let pointer = self.seat.get_pointer(&self.handle, ());
        self.relative
            .get_relative_pointer(&pointer, &self.handle, ());
        self.holding.lock_pointer(
            &self.surface,
            &pointer,
            None,
            Lifetime::Persistent,
            &self.handle,
            (),
        );
        self.running.flush();
    }

    /// Leaves `xdg_toplevel.close` requests unacknowledged, like an
    /// unresponsive app that can only be removed by killing its client.
    pub fn ignore_close(&self) {
        self.ignore_close.store(true, Ordering::Relaxed);
    }

    /// Whether the compositor has severed this window's Wayland connection.
    pub fn disconnected(&self) -> bool {
        self.running
            .thread
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    /// Whether it keeps the session from going idle while it is shown.
    pub fn inhibit_idle(&self, inhibit: bool) {
        let mut inhibitor = self.inhibitor.lock().expect("the inhibitor");
        if let Some(inhibitor) = inhibitor.take() {
            inhibitor.destroy();
        }
        if inhibit {
            *inhibitor = Some(
                self.inhibit
                    .create_inhibitor(&self.surface, &self.handle, ()),
            );
        }
        self.running.flush();
    }
}

struct Canvas {
    size: (i32, i32),
    color: u32,
}

pub(super) struct WindowClient {
    surface: WlSurface,
    shm: WlShm,
    canvas: Arc<Mutex<Canvas>>,
    ignore_close: Arc<AtomicBool>,
    pub(super) input: Arc<Mutex<Vec<Input>>>,
    pub(super) typed: Arc<Mutex<Typed>>,
    pub(super) keymap: Option<String>,
    pub(super) modifiers: [u32; 4],
    pub(super) text_inputs: Option<ZwpTextInputManagerV3>,
    pub(super) purpose: ContentPurpose,
    pub(super) browser: bool,
    pub(super) told: Option<(String, i32)>,
    pub(super) committing: Option<String>,
    pub(super) deleting: u32,
    pub(super) field: Option<ZwpTextInputV3>,
    pub(super) keyboard: Option<WlKeyboard>,
    pub(super) pointer: Option<WlPointer>,
    pub(super) touch: Option<WlTouch>,
    _wm_base: XdgWmBase,
    xdg_surface: XdgSurface,
    toplevel: XdgToplevel,
    _decoration: Option<ZxdgToplevelDecorationV1>,
}

impl Dispatch<XdgActivationTokenV1, (XdgActivationV1, WlSurface)> for WindowClient {
    fn event(
        _: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        (activation, surface): &(XdgActivationV1, WlSurface),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token: given } = event {
            activation.activate(given, surface);
            token.destroy();
        }
    }
}

impl Dispatch<XdgWmBase, ()> for WindowClient {
    fn event(
        _: &mut Self,
        wm_base: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for WindowClient {
    fn event(
        client: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            let canvas = client.canvas.lock().expect("the canvas");
            let buffer = solid(&client.shm, canvas.size, canvas.color, handle);
            client.surface.attach(Some(&buffer), 0, 0);
            client
                .surface
                .damage_buffer(0, 0, canvas.size.0, canvas.size.1);
            client.surface.commit();
        }
    }
}

struct Dialog;

impl Dispatch<XdgSurface, WlSurface> for WindowClient {
    fn event(
        client: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        surface: &WlSurface,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            let buffer = solid(&client.shm, DIALOG_SIZE, 0xF0F0F0, handle);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, DIALOG_SIZE.0, DIALOG_SIZE.1);
            surface.commit();
        }
    }
}

impl Dispatch<XdgToplevel, Dialog> for WindowClient {
    fn event(
        _: &mut Self,
        _: &XdgToplevel,
        _: xdg_toplevel::Event,
        _: &Dialog,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgToplevel, ()> for WindowClient {
    fn event(
        client: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                client.canvas.lock().expect("the canvas").size = if width > 0 && height > 0 {
                    (width, height)
                } else {
                    WINDOW_SIZE
                };
            }
            // Asked to close, it does, as an app with nothing to save would.
            xdg_toplevel::Event::Close => {
                if client.ignore_close.load(Ordering::Relaxed) {
                    return;
                }
                client.toplevel.destroy();
                client.xdg_surface.destroy();
                client.surface.attach(None, 0, 0);
                client.surface.commit();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgDecorationManagerV1, ()> for WindowClient {
    fn event(
        _: &mut Self,
        _: &ZxdgDecorationManagerV1,
        _: <ZxdgDecorationManagerV1 as wayland_client::Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, ()> for WindowClient {
    fn event(
        _: &mut Self,
        _: &ZxdgToplevelDecorationV1,
        _: zxdg_toplevel_decoration_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

ignore_events!(WindowClient: WlCompositor, WlSurface, WlShm, WlShmPool, ZwpIdleInhibitManagerV1, ZwpIdleInhibitorV1, XdgToplevelIconManagerV1, XdgToplevelIconV1, XdgSystemBellV1, XdgActivationV1);

impl Dispatch<WlBuffer, ()> for WindowClient {
    fn event(
        _: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for WindowClient {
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

wayland_client::delegate_noop!(WindowClient: ignore ZwpPointerConstraintsV1);
wayland_client::delegate_noop!(WindowClient: ignore ZwpLockedPointerV1);
wayland_client::delegate_noop!(WindowClient: ignore ZwpRelativePointerManagerV1);
