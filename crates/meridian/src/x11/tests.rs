use meridian_config::groups::{Antialiasing, Hinting};

use super::{menu_on_output, xsettings};
use crate::{
    geometry::{Logical, Rectangle},
    settings::{Desktop, ToolkitLook},
    xwayland::wm::{Asked, Setting},
};

fn told(scale: f64, desktop: &Desktop) -> std::collections::HashMap<String, Setting> {
    let Asked::Settings(settings) = xsettings(scale, desktop) else {
        panic!("settings");
    };
    settings.into_iter().collect()
}

#[test]
fn a_scale_of_one_and_a_half_is_told_as_dpi_and_a_whole_factor() {
    let told = told(1.5, &Desktop::default());
    assert_eq!(told["Xft/DPI"], Setting::Integer(147_456));
    assert_eq!(told["Gdk/WindowScalingFactor"], Setting::Integer(1));
    assert_eq!(told["Gdk/UnscaledDPI"], Setting::Integer(147_456));
    assert!(!told.contains_key("Net/ThemeName"));
}

#[test]
fn the_look_is_told_as_x11_toolkits_name_it() {
    let mut desktop = Desktop::default();
    desktop.animations.enabled = false;
    desktop.look.icon_theme = "Papirus".to_owned();
    desktop.look.cursor_theme = "Adwaita".to_owned();
    desktop.look.cursor_size = 24;
    desktop.look.toolkits = Some(ToolkitLook {
        theme: "Adwaita-dark".to_owned(),
        font: "Sans 11".to_owned(),
        antialiasing: Antialiasing::Subpixel,
        hinting: Hinting::Slight,
        text_scaling: 1.25,
        sound_theme: "freedesktop".to_owned(),
        event_sounds: true,
        button_layout: "close:".to_owned(),
    });
    let told = told(2.0, &desktop);
    let string = |value: &str| Setting::String(value.to_owned());
    assert_eq!(told["Net/ThemeName"], string("Adwaita-dark"));
    assert_eq!(told["Net/IconThemeName"], string("Papirus"));
    assert_eq!(told["Gtk/FontName"], string("Sans 11"));
    assert_eq!(told["Xft/Antialias"], Setting::Integer(1));
    assert_eq!(told["Xft/RGBA"], string("rgb"));
    assert_eq!(told["Xft/Hinting"], Setting::Integer(1));
    assert_eq!(told["Xft/HintStyle"], string("hintslight"));
    assert_eq!(told["Net/SoundThemeName"], string("freedesktop"));
    assert_eq!(told["Net/EnableEventSounds"], Setting::Integer(1));
    assert_eq!(told["Gtk/DecorationLayout"], string("close:"));
    assert_eq!(told["Gtk/EnableAnimations"], Setting::Integer(0));
    assert_eq!(told["Gtk/CursorThemeName"], string("Adwaita"));
    assert_eq!(told["Gtk/CursorThemeSize"], Setting::Integer(48));
    // Text a quarter larger, on windows scaled by two.
    assert_eq!(told["Xft/DPI"], Setting::Integer(245_760));
    assert_eq!(told["Gdk/UnscaledDPI"], Setting::Integer(122_880));
}

#[test]
fn waiting_x11_sockets_unregister_without_warning_when_client_connects() {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use calloop::{EventLoop, LoopHandle, RegistrationToken};
    use rustix::pipe::{PipeFlags, pipe_with};
    use tracing::{Event, Level, Metadata, Subscriber, field::Visit, span};

    struct RecordWarnings(Arc<Mutex<Vec<String>>>);

    struct MessageVisitor(String);

    impl Visit for MessageVisitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    impl Subscriber for RecordWarnings {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            *metadata.level() <= Level::WARN
        }

        fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

        fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut visitor = MessageVisitor(String::new());
            event.record(&mut visitor);
            self.0.lock().expect("lock warnings").push(visitor.0);
        }

        fn enter(&self, _span: &span::Id) {}

        fn exit(&self, _span: &span::Id) {}
    }

    struct WakeState {
        handle: LoopHandle<'static, Self>,
        waiting: Vec<RegistrationToken>,
        woke: bool,
    }

    let (read_a, write_a) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("pipe a");
    let (read_b, _write_b) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("pipe b");
    let mut event_loop: EventLoop<'static, WakeState> = EventLoop::try_new().expect("event loop");
    let handle = event_loop.handle();
    let waiting = super::watch_x11_sockets(&handle, &[read_a, read_b], |state| {
        state.handle.insert_idle(|state| {
            state.woke = true;
            for token in state.waiting.drain(..) {
                state.handle.remove(token);
            }
        });
    });
    let mut state = WakeState {
        handle,
        waiting,
        woke: false,
    };

    let warnings = Arc::new(Mutex::new(Vec::new()));
    let subscriber = RecordWarnings(Arc::clone(&warnings));
    tracing::subscriber::with_default(subscriber, || {
        rustix::io::write(&write_a, b"x").expect("signal socket readiness");
        event_loop
            .dispatch(Some(Duration::from_millis(50)), &mut state)
            .expect("dispatch");
    });

    assert!(state.woke, "connecting client must trigger idle start");
    let recorded = warnings.lock().expect("lock warnings");
    assert!(
        recorded.is_empty(),
        "unregistering waiting X11 sockets must not log calloop warnings: {recorded:?}"
    );
}

#[test]
fn menu_on_output_matches_partial_overlap_across_edges() {
    let rect = |x, y, w, h| Rectangle::<i32, Logical>::new((x, y).into(), (w, h).into());
    let output_0 = rect(0, 0, 1280, 720);
    let output_1 = rect(1280, 0, 1280, 720);

    // Origin left of output 0 but extending onto it.
    assert!(menu_on_output(output_0, rect(-40, 100, 200, 120)));
    // Origin on output 0 straddling into output 1.
    assert!(menu_on_output(output_1, rect(1200, 100, 200, 120)));
    // Completely outside output 0.
    assert!(!menu_on_output(output_0, rect(1280, 100, 200, 120)));
}

fn setup_test_x11(
    state: &mut crate::state::State,
) -> (
    std::sync::mpsc::Receiver<Asked>,
    std::os::unix::net::UnixStream,
) {
    let (server_end, client_end) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let client = state
        .display
        .insert_client(
            server_end,
            std::sync::Arc::new(crate::state::ClientState {
                xwayland: true,
                ..crate::state::ClientState::default()
            }),
        )
        .expect("xwayland client");
    let (link, asked_rx) = crate::xwayland::wm::Link::test_pair();
    let shared = std::rc::Rc::new(crate::xwayland::Shared::new());
    shared.connect(link);
    state.runtime.x11 = Some(super::Xwayland {
        server: crate::xwayland::server::Server::empty(),
        client,
        shared,
        spawning: None,
        starting: None,
        hearing: None,
        windows: std::collections::HashMap::new(),
        surfaces_by_serial: std::collections::HashMap::new(),
        windows_by_serial: std::collections::HashMap::new(),
        last_serial: 0,
        started: std::time::Instant::now(),
        icons: std::collections::HashMap::new(),
    });
    (asked_rx, client_end)
}

fn add_mapped_x11_window(
    event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
    state: &mut crate::state::State,
    xwin: x11rb::protocol::xproto::Window,
    size: (i32, i32),
    properties: crate::xwayland::wm::Properties,
    parent: Option<wayland_server::protocol::wl_surface::WlSurface>,
) -> (crate::shell::tests::TestClient, crate::window::WindowId) {
    let (raw_client, surface) =
        crate::shell::tests::TestClient::spawn_raw_surface(event_loop, state, size);
    let shared = std::rc::Rc::clone(&state.runtime.x11.as_ref().expect("x11").shared);
    let x11 = crate::xwayland::X11Window::new(
        xwin,
        &shared,
        false,
        crate::xwayland::wm::Geometry {
            x: 100,
            y: 100,
            width: size.0.cast_unsigned(),
            height: size.1.cast_unsigned(),
        },
        Box::new(properties),
    );
    state
        .runtime
        .x11
        .as_mut()
        .expect("x11")
        .windows
        .insert(xwin, x11.clone());
    let id = state.shell.next_window_id();
    let workspace = state.ordinary_workspace();
    let mut window = crate::window::Window::new_x11(id, x11, surface, workspace);
    window.x11_parent = parent;
    window.mapped = true;
    window.placed = true;
    window.location = (100, 100).into();
    window.surfaces_committed();
    state.shell.windows.push(window);
    (raw_client, id)
}

#[test]
fn csd_configure_request_subtracts_frame_extents_before_configuring() {
    let (mut event_loop, mut state) = crate::shell::tests::headless_state((1280, 800), None);
    let (asked_rx, _keep_client) = setup_test_x11(&mut state);
    let properties = crate::xwayland::wm::Properties {
        frameless: true,
        frame_extents: crate::xwayland::wm::Extents {
            left: 20,
            right: 20,
            top: 20,
            bottom: 20,
        },
        ..crate::xwayland::wm::Properties::default()
    };
    let (client, id) = add_mapped_x11_window(
        &mut event_loop,
        &mut state,
        10,
        (440, 340),
        properties,
        None,
    );
    while asked_rx.try_recv().is_ok() {}

    state.heard_from_x11(crate::xwayland::wm::WmEvent::ConfigureRequest {
        window: 10,
        x: None,
        y: None,
        width: Some(440),
        height: Some(340),
    });

    let configured = asked_rx
        .try_iter()
        .find_map(|asked| match asked {
            Asked::Configure {
                window: 10,
                geometry,
            } => Some(geometry),
            _ => None,
        })
        .expect("configure sent");
    assert_eq!(
        (configured.width, configured.height),
        (440, 340),
        "CSD ConfigureRequest must not double-add _GTK_FRAME_EXTENTS"
    );
    assert_eq!(
        state.shell.window(id).expect("window").asked_size(),
        Some(crate::geometry::Size::from((400, 300)))
    );

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn unmapping_x11_parent_clears_transient_link_and_live_modal_syncs_dialog() {
    let (mut event_loop, mut state) = crate::shell::tests::headless_state((1280, 800), None);
    let (_asked_rx, _keep_client) = setup_test_x11(&mut state);
    let (parent_client, parent_id) = add_mapped_x11_window(
        &mut event_loop,
        &mut state,
        20,
        (400, 300),
        crate::xwayland::wm::Properties::default(),
        None,
    );
    state.move_to(parent_id, (300, 200).into());
    let parent_surface = state
        .shell
        .window(parent_id)
        .expect("parent")
        .wl_surface()
        .clone();
    let child_props = crate::xwayland::wm::Properties {
        transient_for: Some(20),
        ..crate::xwayland::wm::Properties::default()
    };
    let (child_client, child_id) = add_mapped_x11_window(
        &mut event_loop,
        &mut state,
        21,
        (200, 120),
        child_props,
        Some(parent_surface),
    );
    state.move_to(child_id, (10, 10).into());
    state.sync_window_capabilities(child_id);
    assert!(!state.shell.window(child_id).expect("child").no_maximize);

    // Enabling MODAL live must sync capabilities, attach over parent, and queue a frame.
    state.heard_from_x11(crate::xwayland::wm::WmEvent::StateRequest {
        window: 21,
        states: crate::xwayland::wm::States::MODAL,
        mask: crate::xwayland::wm::States::MODAL,
    });
    let child = state.shell.window(child_id).expect("child");
    assert!(child.no_maximize, "live MODAL must disallow maximize");
    assert_ne!(
        child.location,
        crate::geometry::Point::from((10, 10)),
        "live MODAL must center dialog over parent via attach_dialogs"
    );

    // Unmapping parent must clear stale x11_parent and mark child orphaned.
    state.heard_from_x11(crate::xwayland::wm::WmEvent::Unmapped(20));
    let child = state.shell.window(child_id).expect("child");
    assert!(
        child.x11_parent.is_none(),
        "unmapping X11 parent must clear child.x11_parent"
    );
    assert!(
        child.orphaned,
        "unmapping top-level X11 parent must mark child.orphaned"
    );

    child_client.finish(&mut event_loop, &mut state);
    parent_client.finish(&mut event_loop, &mut state);
}
