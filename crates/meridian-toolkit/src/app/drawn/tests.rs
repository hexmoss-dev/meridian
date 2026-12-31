mod damage;
mod measure;
mod opaque;
mod popovers;
mod submit;

fn dispatch_input<M: Clone + 'static>(
    drawn_state: &mut crate::app::Drawn,
    root: &mut crate::tree::Node<M>,
    typesetter: &mut meridian_text::Typesetter,
    now: std::time::Instant,
    input: &crate::seat::Input,
) -> Vec<M> {
    let mut told = Vec::new();
    let mut wakes = Vec::new();
    let mut clips = Vec::new();
    let mut lifts = Vec::new();
    let mut taking = None;
    let mut more = false;
    let mut felt = Vec::new();
    let mut heard = crate::app::Heard {
        now,
        typesetter,
        told: &mut told,
        wakes: &mut wakes,
        clips: &mut clips,
        lifts: &mut lifts,
        taking: &mut taking,
        more: &mut more,
        felt: &mut felt,
    };
    drawn_state.route((input, now), root, &mut heard);
    let mut local_lifts = Vec::new();
    drawn_state
        .fingers
        .take(root, input, now, now, heard.told, &mut local_lifts);
    drawn_state.route_pointer_buttons(input, root, &mut heard);
    told
}

struct FakeShowing {
    inputs: std::cell::RefCell<Vec<(crate::seat::Input, std::time::Instant)>>,
    surface: wayland_client::protocol::wl_surface::WlSurface,
    _connection: wayland_client::Connection,
}

impl FakeShowing {
    fn new(inputs: Vec<(crate::seat::Input, std::time::Instant)>) -> Self {
        use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};

        let (client, _server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let connection = Connection::from_socket(client).expect("wayland connection");
        let surface = WlSurface::inert(connection.backend().downgrade());
        Self {
            inputs: std::cell::RefCell::new(inputs),
            surface,
            _connection: connection,
        }
    }
}

impl crate::surface::Showing for FakeShowing {
    fn size(&self) -> Option<(u32, u32)> {
        Some((200, 200))
    }

    fn closed(&self) -> bool {
        false
    }

    fn pending(&self) -> bool {
        false
    }

    fn take_settled(&self) -> Vec<u32> {
        Vec::new()
    }

    fn take_input(&self) -> Vec<(crate::seat::Input, std::time::Instant)> {
        std::mem::take(&mut *self.inputs.borrow_mut())
    }

    fn put_back(&self, input: Vec<(crate::seat::Input, std::time::Instant)>) {
        *self.inputs.borrow_mut() = input;
    }

    fn edit(&self, _: &[meridian_canvas::Edit]) {}

    fn take_frame(&self) -> bool {
        false
    }

    fn await_frame(&self) {}

    fn wl_surface(&self) -> &wayland_client::protocol::wl_surface::WlSurface {
        &self.surface
    }

    fn want_cursor(&self, _: Option<crate::view::Cursor>) {}
}

fn take_wakes(
    drawn_state: &mut crate::app::Drawn,
    root: &mut crate::tree::Node<()>,
    inputs: Vec<(crate::seat::Input, std::time::Instant)>,
    now: std::time::Instant,
) -> Vec<std::time::Instant> {
    let showing = FakeShowing::new(inputs);
    let mut gone = Vec::new();
    let mut typesetter = meridian_text::Typesetter::default();
    let mut told = Vec::new();
    let mut wakes = Vec::new();
    let mut clips = Vec::new();
    let mut lifts = Vec::new();
    let mut taking = None;
    let mut more = false;
    let mut felt = Vec::new();
    let mut heard = crate::app::Heard {
        now,
        typesetter: &mut typesetter,
        told: &mut told,
        wakes: &mut wakes,
        clips: &mut clips,
        lifts: &mut lifts,
        taking: &mut taking,
        more: &mut more,
        felt: &mut felt,
    };
    let _ = drawn_state.take(&showing, (root, &mut gone), None, false, &mut heard);
    wakes
}

fn write_wl_global(
    stream: &mut std::os::unix::net::UnixStream,
    registry: u32,
    name: u32,
    interface: &str,
    version: u32,
) {
    use std::io::Write;

    let len = interface.len() + 1;
    let padded = (len + 3) & !3;
    let size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
    let mut msg = Vec::with_capacity(size as usize);
    msg.extend_from_slice(&registry.to_ne_bytes());
    msg.extend_from_slice(&(size << 16).to_ne_bytes());
    msg.extend_from_slice(&name.to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(len).expect("str len").to_ne_bytes());
    msg.extend_from_slice(interface.as_bytes());
    msg.resize(msg.len() + (padded - interface.len()), 0);
    msg.extend_from_slice(&version.to_ne_bytes());
    let _ = stream.write_all(&msg);
}

type PopupStubServer = (
    std::os::unix::net::UnixStream,
    std::sync::Arc<std::sync::Mutex<Vec<(u32, u32)>>>,
    std::thread::JoinHandle<()>,
);

fn spawn_popup_stub_server() -> PopupStubServer {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let grabs = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&grabs);
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let (mut reg_id, mut wm_base_id) = (None, None);
        let mut xdg_surfaces = Vec::new();
        let mut xdg_popups = Vec::new();
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes(header[0..4].try_into().expect("obj"));
            let word = u32::from_ne_bytes(header[4..8].try_into().expect("word"));
            let size = (word >> 16) as usize;
            let opcode = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            if object == 1 && opcode == 1 && payload.len() >= 4 {
                let reg = u32::from_ne_bytes(payload[0..4].try_into().expect("reg"));
                reg_id = Some(reg);
                write_wl_global(&mut server, reg, 1, "wl_compositor", 4);
                write_wl_global(&mut server, reg, 2, "xdg_wm_base", 3);
                write_wl_global(
                    &mut server,
                    reg,
                    3,
                    "meridian_canvas_manager_v1",
                    meridian_canvas::WIRE_PROTOCOL_VERSION,
                );
                write_wl_global(&mut server, reg, 4, "wl_seat", 5);
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                let cb = u32::from_ne_bytes(payload[0..4].try_into().expect("cb"));
                let mut reply = Vec::with_capacity(24);
                reply.extend_from_slice(&cb.to_ne_bytes());
                reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                reply.extend_from_slice(&0_u32.to_ne_bytes());
                reply.extend_from_slice(&1_u32.to_ne_bytes());
                reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                reply.extend_from_slice(&cb.to_ne_bytes());
                let _ = server.write_all(&reply);
            } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
                let name = u32::from_ne_bytes(payload[0..4].try_into().expect("name"));
                let tail = payload.len() - 4;
                let new_id = u32::from_ne_bytes(payload[tail..].try_into().expect("id"));
                if name == 2 {
                    wm_base_id = Some(new_id);
                }
            } else if Some(object) == wm_base_id && opcode == 2 && payload.len() >= 4 {
                xdg_surfaces.push(u32::from_ne_bytes(payload[0..4].try_into().expect("xdg")));
            } else if xdg_surfaces.contains(&object) && opcode == 2 && payload.len() >= 4 {
                xdg_popups.push(u32::from_ne_bytes(payload[0..4].try_into().expect("popup")));
            } else if xdg_popups.contains(&object) && opcode == 1 && payload.len() >= 8 {
                let serial = u32::from_ne_bytes(payload[4..8].try_into().expect("serial"));
                recorded.lock().expect("grabs").push((object, serial));
            }
        }
    });
    (client, grabs, thread)
}

fn dummy_placement() -> crate::surface::Placement {
    crate::surface::Placement {
        anchor: (0, 0, 10, 10),
        size: (80, 40),
        side: crate::view::Side::Bottom,
        align: crate::view::Align::Start,
        offset: (0, 0),
        pointer: false,
    }
}

fn dismissible_popover<M>(dismissed: M, submenu: bool) -> crate::tree::Popover<M> {
    crate::tree::Popover {
        side: crate::view::Side::Bottom,
        options: crate::view::PopoverOptions {
            dismissed: Some(dismissed),
            submenu,
            ..crate::view::PopoverOptions::default()
        },
        root: crate::tree::Node::new(crate::view::empty()),
        gone: Vec::new(),
        keyed: false,
        at: None,
        lazy: false,
        builtin_text: false,
        styled_with: None,
        touch_finger: None,
        touch_inline: false,
    }
}

fn test_node_id(raw: u32) -> meridian_canvas::NodeId {
    meridian_canvas::NodeId(std::num::NonZeroU32::new(raw).expect("non-zero id"))
}

struct RecordingShowing {
    surface: wayland_client::protocol::wl_surface::WlSurface,
    edits: std::cell::RefCell<Vec<meridian_canvas::Edit>>,
}

impl RecordingShowing {
    fn new(display: &crate::display::Display) -> Self {
        let surface = {
            let shared = display.shared();
            shared.globals.compositor.create_surface(
                &shared.handle,
                std::sync::Arc::new(std::sync::Mutex::new(crate::surface::Told::default())),
            )
        };
        Self {
            surface,
            edits: std::cell::RefCell::new(Vec::new()),
        }
    }
}

impl crate::surface::Showing for RecordingShowing {
    fn size(&self) -> Option<(u32, u32)> {
        None
    }
    fn closed(&self) -> bool {
        false
    }
    fn pending(&self) -> bool {
        false
    }
    fn take_settled(&self) -> Vec<u32> {
        Vec::new()
    }
    fn take_input(&self) -> Vec<(crate::seat::Input, std::time::Instant)> {
        Vec::new()
    }
    fn put_back(&self, _: Vec<(crate::seat::Input, std::time::Instant)>) {}
    fn edit(&self, edits: &[meridian_canvas::Edit]) {
        self.edits.borrow_mut().extend_from_slice(edits);
    }
    fn take_frame(&self) -> bool {
        true
    }
    fn await_frame(&self) {}
    fn wl_surface(&self) -> &wayland_client::protocol::wl_surface::WlSurface {
        &self.surface
    }
    fn want_cursor(&self, _: Option<crate::view::Cursor>) {}
}

fn find_group_id_by_key<M>(
    node: &crate::tree::Node<M>,
    key: crate::view::Key,
) -> Option<meridian_canvas::NodeId> {
    if node.key == Some(key) {
        return node.sent.group.as_ref().map(|(id, _)| *id);
    }
    node.children
        .iter()
        .find_map(|child| find_group_id_by_key(child, key))
}

struct ViewDrawHarness {
    drawn: crate::app::Drawn,
    root: crate::tree::Node<()>,
    gone: Vec<crate::tree::Node<()>>,
    showing: RecordingShowing,
    display: crate::display::Display,
    typesetter: meridian_text::Typesetter,
    server: Option<std::thread::JoinHandle<()>>,
}

impl ViewDrawHarness {
    fn new(view: crate::View<()>, style: &meridian_style::Style) -> Self {
        use crate::{display::Display, focus::touch_tests::spawn_loupe_stub_server};

        let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
        let display = Display::from_socket(client).expect("display");
        let showing = RecordingShowing::new(&display);
        let root = crate::tree::Node::new(view.styled_in(style));
        Self {
            drawn: crate::app::Drawn::default(),
            root,
            gone: Vec::new(),
            showing,
            display,
            typesetter: meridian_text::Typesetter::default(),
            server: Some(server),
        }
    }

    fn draw_at(
        &mut self,
        view: Option<crate::View<()>>,
        size: (u32, u32),
        style: &meridian_style::Style,
    ) -> Vec<meridian_canvas::Edit> {
        if let Some(view) = view {
            self.root.update(view.styled_in(style), &mut self.gone);
        }
        self.showing.edits.borrow_mut().clear();
        let on = crate::app::On {
            surface: &self.showing,
            parent: None,
            size,
            content: crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: size.0 as f32,
                height: size.1 as f32,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
            snap_glass_ink: false,
        };
        let _ = self.drawn.draw(
            on,
            &mut self.root,
            &mut self.gone,
            None,
            &self.display,
            &mut self.typesetter,
            style,
        );
        std::mem::take(&mut *self.showing.edits.borrow_mut())
    }

    fn finish(mut self) {
        let server = self.server.take();
        drop(self);
        if let Some(server) = server {
            server.join().expect("server thread");
        }
    }
}

fn has_channel_animation(
    edits: &[meridian_canvas::Edit],
    channel: meridian_canvas::Channel,
) -> bool {
    edits
        .iter()
        .any(|edit| matches!(edit, meridian_canvas::Edit::Animate(anim) if anim.channel == channel))
}
