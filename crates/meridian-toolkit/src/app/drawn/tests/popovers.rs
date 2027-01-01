use super::{
    dismissible_popover, dispatch_input, dummy_placement, spawn_popup_stub_server, take_wakes,
    test_node_id,
};

fn modal_tooltip_view(modal: bool) -> crate::view::View<()> {
    use crate::view::{Align, View, WidgetAccess, WidgetInput, WidgetLayout, empty};

    let base = empty()
        .min_size(100.0, 100.0)
        .align(Align::Start, Align::Start)
        .tooltip("Tab tip");
    let mut view: View<()> = if modal {
        let sheet = empty()
            .min_size(60.0, 60.0)
            .align(Align::Center, Align::Center)
            .input_region()
            .tooltip("Dialog tip");
        crate::overlay![base, crate::overlay![crate::dialog::scrim(None), sheet]].into()
    } else {
        crate::overlay![base].into()
    };
    view.in_style(&meridian_style::Style::new(
        meridian_style::Choices::default(),
    ));
    view
}

fn mount_modal_tooltip(root: &mut crate::tree::Node<()>) {
    let mut gone = Vec::new();
    root.update(modal_tooltip_view(true), &mut gone);
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    root.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(root, &mut typesetter, &mut ids);
}

fn hover_at(
    drawn_state: &mut crate::app::Drawn,
    root: &mut crate::tree::Node<()>,
    at: (f32, f32),
    now: std::time::Instant,
) {
    let _ = take_wakes(
        drawn_state,
        root,
        vec![(
            crate::seat::Input::Moved {
                by: crate::view::Finger::Pointer,
                x: at.0,
                y: at.1,
            },
            now,
        )],
        now,
    );
}

#[test]
fn drawn_tooltips_clears_occluded_tooltip_when_modal_mounts_without_pointer_move() {
    use std::time::Instant;

    use meridian_style::{Choices, Style};

    use crate::{
        app::Drawn,
        draw::drawn,
        input::{Frame, TOOLTIP_WAIT},
        tree::Rest,
    };

    let style = Style::new(Choices::default());
    let mut root = drawn(modal_tooltip_view(false), 200.0, 200.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();

    hover_at(&mut drawn_state, &mut root, (50.0, 50.0), now);
    let _ = take_wakes(&mut drawn_state, &mut root, Vec::new(), now + TOOLTIP_WAIT);
    drawn_state.tooltips(&mut root, &style);
    assert_eq!(root.children[0].rest, Some(Rest::Long));
    assert!(root.children[0].tooltip.is_some());

    let mut anchors = Vec::new();
    super::super::anchored(&root, Frame::SURFACE, &mut anchors);
    assert_eq!(anchors.len(), 1);

    mount_modal_tooltip(&mut root);
    drawn_state.tooltips(&mut root, &style);

    assert_eq!(root.children[0].rest, None);
    assert!(root.children[0].tooltip.is_none());
    assert!(!drawn_state.fingers.rests());
    anchors.clear();
    super::super::anchored(&root, Frame::SURFACE, &mut anchors);
    assert_eq!(anchors, []);

    let moved = now + TOOLTIP_WAIT;
    hover_at(&mut drawn_state, &mut root, (100.0, 100.0), moved);
    let _ = take_wakes(
        &mut drawn_state,
        &mut root,
        Vec::new(),
        moved + TOOLTIP_WAIT,
    );
    drawn_state.tooltips(&mut root, &style);
    drawn_state.tooltips(&mut root, &style);
    assert_eq!(root.children[1].children[1].rest, Some(Rest::Long));
    assert!(root.children[1].children[1].tooltip.is_some());
    anchors.clear();
    super::super::anchored(&root, Frame::SURFACE, &mut anchors);
    assert_eq!(anchors.len(), 1);
}

#[test]
fn drawn_tooltips_cancels_pending_tooltip_when_modal_mounts() {
    use std::time::Instant;

    use meridian_style::{Choices, Style};

    use crate::{app::Drawn, draw::drawn, input::TOOLTIP_WAIT, tree::Rest};

    let style = Style::new(Choices::default());
    let mut root = drawn(modal_tooltip_view(false), 200.0, 200.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();

    hover_at(&mut drawn_state, &mut root, (50.0, 50.0), now);
    assert!(matches!(root.children[0].rest, Some(Rest::Since(_))));

    mount_modal_tooltip(&mut root);
    drawn_state.tooltips(&mut root, &style);

    assert_eq!(root.children[0].rest, None);
    assert!(!drawn_state.fingers.rests());

    let _ = take_wakes(&mut drawn_state, &mut root, Vec::new(), now + TOOLTIP_WAIT);
    drawn_state.tooltips(&mut root, &style);
    assert!(root.children[0].tooltip.is_none());
}

#[test]
fn child_popup_inherits_parent_grab_even_when_not_a_submenu() {
    use crate::{
        app::Popup,
        display::Display,
        surface::{Parent, WindowOptions, WindowSurface},
        view::Finger,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, grabs, server) = spawn_popup_stub_server();
    let display = Display::from_socket(client).expect("display");
    {
        let shared = display.shared();
        let mut heard = shared.heard.borrow_mut();
        let seat = heard.seats[0].clone();
        heard.grab_serial = Some((seat, 77));
    }
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

    // Ungrabbed parent popup (e.g. deferred touch context menu) with a
    // non-submenu dismissible child popover: child must NOT grab.
    let mut parent_pop = dismissible_popover(1_u8, false);
    let ungrabbed_parent = Popup::new(
        test_node_id(1),
        dummy_placement(),
        &mut parent_pop,
        (&display, Parent::Window(&window)),
        Some(Finger::Touch(1)),
        true,
    );
    assert!(!ungrabbed_parent.grabs);

    let mut child_pop = dismissible_popover(2_u8, false);
    let child_of_ungrabbed = Popup::new(
        test_node_id(2),
        dummy_placement(),
        &mut child_pop,
        (&display, Parent::Popup(&ungrabbed_parent.surface)),
        None,
        false,
    );
    display.roundtrip();
    assert!(
        !child_of_ungrabbed.grabs,
        "non-submenu popover under an ungrabbed parent must not grab"
    );
    assert!(
        grabs.lock().expect("grabs").is_empty(),
        "no xdg_popup::grab request may be sent over an ungrabbed parent"
    );

    // Grabbed parent popup with a non-submenu dismissible child popover:
    // child inherits the parent's grab serial.
    let mut grabbed_parent_pop = dismissible_popover(3_u8, false);
    let grabbed_parent = Popup::new(
        test_node_id(3),
        dummy_placement(),
        &mut grabbed_parent_pop,
        (&display, Parent::Window(&window)),
        None,
        false,
    );
    assert!(grabbed_parent.grabs);

    let mut child_pop_grabbed = dismissible_popover(4_u8, false);
    let child_of_grabbed = Popup::new(
        test_node_id(4),
        dummy_placement(),
        &mut child_pop_grabbed,
        (&display, Parent::Popup(&grabbed_parent.surface)),
        None,
        false,
    );
    display.roundtrip();
    assert!(child_of_grabbed.grabs);
    let sent_serials: Vec<u32> = grabs
        .lock()
        .expect("grabs")
        .iter()
        .map(|&(_, serial)| serial)
        .collect();
    assert_eq!(sent_serials, vec![77, 77]);

    drop(child_of_grabbed);
    drop(grabbed_parent);
    drop(child_of_ungrabbed);
    drop(ungrabbed_parent);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

fn assert_non_owned_deferred_popup_does_not_promote(
    display: &crate::display::Display,
    window: &crate::surface::WindowSurface,
    finger: crate::view::Finger,
    now: std::time::Instant,
    typesetter: &mut meridian_text::Typesetter,
) {
    use crate::{
        WidgetLayout,
        app::{Drawn, Popup},
        draw::drawn,
        seat::Input,
        surface::Parent,
        view::empty,
    };

    let mut root_ext = drawn(empty::<u8>().min_size(100.0, 100.0), 100.0, 100.0);
    let ext_anchor = crate::input::id_of(&root_ext).expect("ext anchor");
    root_ext.popover = Some(Box::new(dismissible_popover(9_u8, false)));
    let mut ext_drawn = Drawn::default();
    let ext_popover = root_ext.popover.as_mut().expect("ext popover");
    ext_drawn.popups.push(Popup::new(
        ext_anchor,
        dummy_placement(),
        ext_popover,
        (display, Parent::Window(window)),
        Some(finger),
        true,
    ));
    let emitted = dispatch_input(
        &mut ext_drawn,
        &mut root_ext,
        typesetter,
        now,
        &Input::Focused(false),
    );
    assert_eq!(emitted, vec![9_u8]);
    assert!(ext_drawn.popups[0].dismissed);

    let mut up_told = Vec::new();
    ext_drawn.sync_deferred_popups(
        &mut root_ext,
        &Input::Up { by: finger },
        false,
        &mut up_told,
    );
    assert!(
        !ext_drawn.popups[0].interactive,
        "dismissed deferred touch popup must not promote when finger lifts"
    );
}

#[test]
fn focus_loss_dismisses_deferred_touch_popup_and_blocks_promotion_on_lift() {
    use std::time::Instant;

    use meridian_text::Typesetter;

    use crate::{
        WidgetInput, WidgetLayout,
        app::{Drawn, Popup},
        display::Display,
        draw::drawn,
        seat::Input,
        surface::{Parent, WindowOptions, WindowSurface},
        view::{Finger, Modifiers, View, empty},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _grabs, server) = spawn_popup_stub_server();
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

    // Case 1: owned deferred touch context menu is torn down immediately on focus loss.
    let finger = Finger::Touch(2);
    let view: View<u8> = empty().min_size(100.0, 100.0).context_menu(empty);
    let mut root = drawn(view, 100.0, 100.0);
    let anchor = crate::input::id_of(&root).expect("anchor");
    let mut drawn_state = Drawn::default();
    let now = Instant::now();
    let mut typesetter = Typesetter::default();

    let _ = dispatch_input(
        &mut drawn_state,
        &mut root,
        &mut typesetter,
        now,
        &Input::Down {
            by: finger,
            x: 40.0,
            y: 40.0,
            keys: Modifiers::default(),
        },
    );
    let mut told = Vec::new();
    let _ = drawn_state
        .fingers
        .tick(&mut root, now + crate::input::LONG_PRESS, &mut told);
    assert!(drawn_state.open_pressed(&mut root));
    let popover = root.popover.as_mut().expect("opened context menu");
    drawn_state.popups.push(Popup::new(
        anchor,
        dummy_placement(),
        popover,
        (&display, Parent::Window(&window)),
        Some(finger),
        true,
    ));
    assert_eq!(drawn_state.popups.len(), 1);
    assert!(!drawn_state.popups[0].interactive);
    assert_eq!(drawn_state.popups[0].deferred_touch, Some(finger));

    let _ = dispatch_input(
        &mut drawn_state,
        &mut root,
        &mut typesetter,
        now,
        &Input::Focused(false),
    );
    assert!(
        drawn_state.popups.is_empty(),
        "owned deferred touch popup must be torn down on focus loss"
    );
    assert!(root.popover.is_none());

    assert_non_owned_deferred_popup_does_not_promote(
        &display,
        &window,
        finger,
        now,
        &mut typesetter,
    );

    drop(drawn_state);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn tooltip_popup_follows_app_glass_setting() {
    use super::super::tooltips;
    use crate::{
        WidgetAccess,
        tree::{Node, Rest},
        view::empty,
    };
    use meridian_style::{Choices, Scheme, Style};

    let mut node = Node::new(empty::<()>().tooltip("Preferences"));
    node.rest = Some(Rest::Long);
    for scheme in [Scheme::Light, Scheme::Dark] {
        let on = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });
        let off = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: false,
            ..Choices::default()
        });
        tooltips(&mut node, &on);
        let tip_on = node.tooltip.as_ref().expect("tooltip built when resting");
        assert!(
            tip_on.root.look.glass.is_some(),
            "tooltip must emit glass when app_glass() is ON ({scheme:?})"
        );
        tooltips(&mut node, &off);
        let tip_off = node.tooltip.as_ref().expect("tooltip kept when resting");
        assert!(
            tip_off.root.look.glass.is_none(),
            "tooltip must emit zero glass when app_glass() is OFF ({scheme:?})"
        );
    }
}

#[test]
fn ensure_popup_inherits_parent_motion_pace_before_first_draw() {
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        app::{Drawn, drawn::DrawContext},
        display::Display,
        surface::{Parent, WindowOptions, WindowSurface},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _grabs, server) = spawn_popup_stub_server();
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    for (slot, pace) in [
        (
            1_u8,
            crate::draw::Pace {
                speed: 2.5,
                reduced: false,
                ..crate::draw::Pace::default()
            },
        ),
        (
            2_u8,
            crate::draw::Pace {
                speed: 1.5,
                reduced: true,
                ..crate::draw::Pace::default()
            },
        ),
        (
            3_u8,
            crate::draw::Pace {
                speed: f64::INFINITY,
                reduced: false,
                ..crate::draw::Pace::default()
            },
        ),
    ] {
        let mut drawn = Drawn::default();
        drawn.set_pace(pace);
        let mut popover = dismissible_popover(slot, true);
        let mut ctx = DrawContext {
            display: &display,
            typesetter: &mut typesetter,
            style: &style,
            parent_size: (400, 300),
            scale: 1.0,
            now: std::time::Instant::now(),
        };
        let (popup, _) = drawn.ensure_popup(
            Parent::Window(&window),
            test_node_id(u32::from(slot)),
            (20, 20, 40, 24),
            &mut popover,
            &mut ctx,
        );
        assert_eq!(popup.drawn.fingers.motion_pace(), pace);
        drop(drawn);
    }

    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn layer_popup_grabs_with_serial_zero_without_prior_input_and_prefers_last_input() {
    use crate::{
        app::Popup,
        display::Display,
        surface::{LayerOptions, LayerSurface, Parent},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, grabs, server) = spawn_popup_stub_server();
    let display = Display::from_socket(client).expect("display");
    let layer = LayerSurface::new(&display, &LayerOptions::new());

    let mut first_pop = dismissible_popover(1_u8, false);
    let first = Popup::new(
        test_node_id(1),
        dummy_placement(),
        &mut first_pop,
        (&display, Parent::Layer(&layer)),
        None,
        false,
    );
    assert!(
        first.grabs,
        "dismissible layer popup must grab even without prior input on the layer surface"
    );

    let mut child_pop = dismissible_popover(2_u8, false);
    let child = Popup::new(
        test_node_id(2),
        dummy_placement(),
        &mut child_pop,
        (&display, Parent::Popup(&first.surface)),
        None,
        false,
    );
    assert!(child.grabs);

    {
        let shared = display.shared();
        let mut heard = shared.heard.borrow_mut();
        let seat = heard.seats[0].clone();
        heard.pressed = Some((seat, 91));
    }
    let mut second_pop = dismissible_popover(3_u8, false);
    let second = Popup::new(
        test_node_id(3),
        dummy_placement(),
        &mut second_pop,
        (&display, Parent::Layer(&layer)),
        None,
        false,
    );
    assert!(second.grabs);

    display.roundtrip();
    let sent_serials: Vec<u32> = grabs
        .lock()
        .expect("grabs")
        .iter()
        .map(|&(_, serial)| serial)
        .collect();
    assert_eq!(sent_serials, vec![0, 0, 91]);

    drop(second);
    drop(child);
    drop(first);
    drop(layer);
    drop(display);
    server.join().expect("server thread");
}

fn test_window_shown<M>(
    window: crate::surface::WindowSurface,
    root: crate::tree::Node<M>,
    drawn: crate::app::Drawn,
) -> crate::app::Shown<M> {
    let options = crate::surface::WindowOptions::default();
    crate::app::Shown {
        key: crate::view::Key::of("popup-glass-test"),
        surface: crate::app::Shell::Window {
            options: options.clone(),
            sent: options,
            chosen: None,
            requested: None,
            limits: None,
            surface: Box::new(window),
        },
        root,
        gone: Vec::new(),
        drawn,
        frame_ready: false,
        access: None,
        access_told: None,
        access_keyboard: None,
        access_stale: false,
        access_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
        handle_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
        covered: false,
        told_covered: None,
        gauged: None,
        glass_polarity: meridian_style::BackdropPolarity::new(),
        glass_gauged: None,
        glass_snap: false,
        glass_probe: crate::app::glass::GlassProbe::Done,
        style_override: None,
        behind: None,
        told_behind: None,
        tinting: None,
        tint: None,
        told_tint: None,
        output: None,
        told_output: None,
        active_output: None,
        told_output_info: None,
        scale: None,
        told_scale: None,
        told_close: None,
        state: None,
        told_state: None,
        bounds: None,
        told_bounds: None,
        told_shortcuts: None,
        app_menu: None,
        told_app_menu_active: None,
        app_menu_active: None,
        app_menu_open: None,
        runs: crate::app::SurfaceRuns::default(),
        drawn_once: true,
        told_shown: None,
        told_gone: None,
        fading: None,
        leaving: None,
        fading_out: false,
        faded_in: false,
        left: false,
        hidden: false,
    }
}

fn spawn_glass_popup_stub(
    popup_size: Option<(i32, i32)>,
    behind_light: Option<u32>,
) -> (std::os::unix::net::UnixStream, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};

    let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let (mut reg_id, mut wm_base_id, mut canvas_mgr_id) = (None, None, None);
        let mut xdg_surfaces = Vec::new();
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
            let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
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
                let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                reg_id = Some(reg);
                super::write_wl_global(&mut server, reg, 1, "wl_compositor", 4);
                super::write_wl_global(&mut server, reg, 2, "xdg_wm_base", 3);
                super::write_wl_global(
                    &mut server,
                    reg,
                    3,
                    "meridian_canvas_manager_v1",
                    meridian_canvas::WIRE_PROTOCOL_VERSION,
                );
                super::write_wl_global(&mut server, reg, 4, "wl_seat", 5);
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let mut reply = Vec::with_capacity(24);
                reply.extend_from_slice(&cb.to_ne_bytes());
                reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                reply.extend_from_slice(&0_u32.to_ne_bytes());
                reply.extend_from_slice(&1_u32.to_ne_bytes());
                reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                reply.extend_from_slice(&cb.to_ne_bytes());
                let _ = server.write_all(&reply);
            } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
                let name = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let tail = payload.len() - 4;
                let new_id = u32::from_ne_bytes(payload[tail..].try_into().expect("id"));
                if name == 2 {
                    wm_base_id = Some(new_id);
                } else if name == 3 {
                    canvas_mgr_id = Some(new_id);
                }
            } else if Some(object) == wm_base_id && opcode == 2 && payload.len() >= 4 {
                xdg_surfaces.push(u32::from_ne_bytes(payload[..4].try_into().expect("xdg")));
            } else if xdg_surfaces.contains(&object) && opcode == 2 && payload.len() >= 4 {
                let popup_id = u32::from_ne_bytes(payload[..4].try_into().expect("popup"));
                if let Some((w, h)) = popup_size {
                    let mut pcfg = Vec::with_capacity(24);
                    pcfg.extend_from_slice(&popup_id.to_ne_bytes());
                    pcfg.extend_from_slice(&(24_u32 << 16).to_ne_bytes());
                    pcfg.extend_from_slice(&0_i32.to_ne_bytes());
                    pcfg.extend_from_slice(&0_i32.to_ne_bytes());
                    pcfg.extend_from_slice(&w.to_ne_bytes());
                    pcfg.extend_from_slice(&h.to_ne_bytes());
                    let _ = server.write_all(&pcfg);
                    let mut scfg = Vec::with_capacity(12);
                    scfg.extend_from_slice(&object.to_ne_bytes());
                    scfg.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                    scfg.extend_from_slice(&1_u32.to_ne_bytes());
                    let _ = server.write_all(&scfg);
                }
            } else if Some(object) == canvas_mgr_id && opcode == 1 && payload.len() >= 4 {
                let canvas_id = u32::from_ne_bytes(payload[..4].try_into().expect("canvas"));
                if let Some(light) = behind_light {
                    let mut behind = Vec::with_capacity(12);
                    behind.extend_from_slice(&canvas_id.to_ne_bytes());
                    behind.extend_from_slice(&((12_u32 << 16) | 3).to_ne_bytes());
                    behind.extend_from_slice(&light.to_ne_bytes());
                    let _ = server.write_all(&behind);
                }
            }
        }
    });
    (client, thread)
}

#[test]
fn builtin_text_context_menu_restyles_to_measured_backdrop_matching_base_style() {
    use std::time::Instant;

    use meridian_style::{Choices, Scheme, Style, Tier};

    use crate::{
        Paint, WidgetLayout,
        app::{Drawn, Popup},
        display::Display,
        draw::drawn,
        input::{self, ContextMenuOpen, Secondary},
        surface::{Parent, WindowOptions, WindowSurface},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_glass_popup_stub(None, Some(245));
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

    // Base style is Light (dark ink). Parent flipped over dark media to white ink.
    let base_style = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let flipped_style = base_style.for_glass_polarity(false);
    assert!(base_style.glass_dark_ink());
    assert!(!flipped_style.glass_dark_ink());

    let mut view: crate::View<()> = crate::entry("hello").min_size(180.0, 36.0).into();
    view.in_style(&flipped_style);
    let mut root = drawn(view, 240.0, 80.0);
    let Some(Secondary::TextMenu(anchor, local)) = input::secondary(&root, 40.0, 18.0) else {
        panic!("expected text menu secondary hit on entry");
    };

    let mut drawn_state = Drawn::default();
    assert!(root.open_text_context_menu(
        ContextMenuOpen {
            id: anchor,
            local,
            keyed: false,
            touch: None,
            builtin_text: true,
        },
        &drawn_state.text_actions,
        Some(&flipped_style),
    ));

    let popover = crate::app::drawn::popover(&mut root, anchor).expect("text context menu");
    let white_ink = flipped_style.app_glass_surface(Tier::Menu).foreground;
    let dark_ink = base_style.app_glass_surface(Tier::Menu).foreground;
    assert_eq!(popover.root.look.foreground, Some(Paint::Color(white_ink)));

    let mut popup = Popup::new(
        anchor,
        dummy_placement(),
        popover,
        (&display, Parent::Window(&window)),
        None,
        false,
    );
    popup.glass_gauged = Some((0.0, 0.0, 180.0, 120.0));
    display.roundtrip();
    drawn_state.popups.push(popup);

    let mut shown = test_window_shown(window, root, drawn_state);
    let _ = crate::app::glass::poll_shown_glass(&mut shown, &base_style, Instant::now());

    let restyled =
        crate::app::drawn::popover(&mut shown.root, anchor).expect("text context menu stays open");
    assert_eq!(
        restyled.root.look.foreground,
        Some(Paint::Color(dark_ink)),
        "builtin text menu seeded from flipped parent must restyle when popup backdrop matches base_style"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn frosted_tooltip_keeps_scheme_ink_across_backdrop_polarity_readings() {
    use std::time::Instant;

    use meridian_style::{Choices, Scheme, Style, Tier};

    use crate::{
        Paint, WidgetAccess, WidgetLayout,
        app::{Drawn, Popup},
        display::Display,
        draw::drawn,
        surface::{Parent, WindowOptions, WindowSurface},
        tree::Rest,
        view::empty,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_glass_popup_stub(None, Some(245));
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

    let base_style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let mut view = empty::<()>().min_size(100.0, 40.0).tooltip("Hint");
    view.in_style(&base_style);
    let mut root = drawn(view, 100.0, 40.0);
    let anchor = crate::input::id_of(&root).expect("tooltip anchor");
    root.rest = Some(Rest::Long);
    super::super::tooltips(&mut root, &base_style);

    let mut drawn_state = Drawn::default();
    assert!(!drawn_state.fingers.rests());
    let tooltip = root.tooltip.as_mut().expect("tooltip built");
    let scheme_ink = base_style.app_glass_surface(Tier::Menu).foreground;
    assert_eq!(tooltip.root.look.foreground, Some(Paint::Color(scheme_ink)));

    let mut popup = Popup::new(
        anchor,
        dummy_placement(),
        tooltip,
        (&display, Parent::Window(&window)),
        None,
        false,
    );
    popup.glass_gauged = Some((0.0, 0.0, 80.0, 32.0));
    display.roundtrip();
    drawn_state.popups.push(popup);

    let mut shown = test_window_shown(window, root, drawn_state);
    let _ = crate::app::glass::poll_shown_glass(&mut shown, &base_style, Instant::now());

    let tooltip = shown.root.tooltip.as_ref().expect("tooltip stays open");
    assert_eq!(
        tooltip.root.look.foreground,
        Some(Paint::Color(scheme_ink)),
        "frosted Tier::Menu tooltip keeps fixed theme ink across backdrop polarity readings"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn draw_popover_stages_popup_gauge_atomically_on_draw() {
    use std::time::Instant;

    use meridian_style::{Choices, Scheme, Style};
    use meridian_text::Typesetter;

    use crate::{
        WidgetLayout, WidgetLook,
        app::{Drawn, Popup, glass::GlassProbe},
        display::Display,
        draw::drawn,
        surface::{Parent, WindowOptions, WindowSurface},
        tree::Place,
        view::empty,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_glass_popup_stub(Some((120, 60)), None);
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    let mut root_view = empty::<()>().min_size(100.0, 40.0);
    root_view.in_style(&style);
    let mut root = drawn(root_view, 400.0, 300.0);
    let anchor = crate::input::id_of(&root).expect("anchor");

    let mut card = empty::<()>()
        .min_size(120.0, 60.0)
        .glass(crate::view::Glass::frosted(
            2,
            meridian_canvas::Contrast::Adaptive,
        ));
    card.in_style(&style);
    let mut popover = dismissible_popover((), false);
    popover.root = crate::tree::Node::new(card);
    root.popover = Some(Box::new(popover));
    root.sum();

    let mut drawn_state = Drawn::default();
    let mut popup = Popup::new(
        anchor,
        dummy_placement(),
        root.popover.as_mut().expect("popover"),
        (&display, Parent::Window(&window)),
        None,
        false,
    );
    popup.glass_probe = GlassProbe::Done;
    display.roundtrip();
    drawn_state.popups.push(popup);

    let mut typesetter = Typesetter::default();
    drawn_state.popovers(
        Some(Parent::Window(&window)),
        Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        },
        1.0,
        Instant::now(),
        &mut root,
        &display,
        &mut typesetter,
        &style,
    );

    assert!(
        drawn_state.popups[0].glass_gauged.is_some(),
        "draw_popover must stage popup glass gauge atomically via draw_with_gauge"
    );

    drop(drawn_state);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[derive(Clone, Debug, PartialEq)]
enum FingerMenuMsg {
    Menu(f32, f32),
    Pick,
    Dismiss,
}

fn finger_menu_tile_view(
    style: &meridian_style::Style,
    menu_pos: Option<(f32, f32)>,
) -> crate::View<FingerMenuMsg> {
    use crate::{MenuItem, Widget, WidgetInput, WidgetLayout, menu, menu_at, view::empty};

    let icon = empty()
        .min_size(120.0, 120.0)
        .on_finger_menu(FingerMenuMsg::Menu)
        .draggable("desktop-icon", |_| empty())
        .key("icon");
    let anchor = menu_pos.map(|pos| {
        menu_at(
            pos,
            true,
            menu([vec![MenuItem::new("Open", FingerMenuMsg::Pick)]]),
            FingerMenuMsg::Dismiss,
        )
        .key("menu")
    });
    let mut view: crate::View<FingerMenuMsg> = crate::overlay![icon, ..anchor].into();
    view.in_style(style);
    view
}

#[test]
fn touch_finger_menu_popover_tears_down_when_drag_lifts() {
    use std::time::{Duration, Instant};

    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        app::Drawn,
        display::Display,
        draw::unseen,
        seat::Input,
        surface::{Parent, WindowOptions, WindowSurface},
        tree::{Node, Place},
        view::{Finger, Modifiers},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_glass_popup_stub(Some((120, 60)), None);
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let style = Style::new(Choices::default());
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 300.0,
    };

    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut root = Node::new(finger_menu_tile_view(&style, None));
    root.allocate(place, &mut typesetter);
    unseen(&mut root, &mut typesetter, &mut ids);

    let mut drawn_state = Drawn::default();
    let start = Instant::now();
    let finger = Finger::Touch(0);
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let down = Input::Down {
        by: finger,
        x: 40.0,
        y: 40.0,
        keys: Modifiers::default(),
    };
    let _ = drawn_state
        .fingers
        .take(&mut root, &down, start, start, &mut told, &mut lifts);
    assert!(told.is_empty() && lifts.is_empty());

    let held_at = start + Duration::from_millis(550);
    let _ = drawn_state.fingers.tick(&mut root, held_at, &mut told);
    assert_eq!(told, vec![FingerMenuMsg::Menu(40.0, 40.0)]);
    assert_eq!(drawn_state.fingers.long_press_touch(), Some(finger));

    let mut gone = Vec::new();
    root.update(finger_menu_tile_view(&style, Some((40.0, 40.0))), &mut gone);
    root.allocate(place, &mut typesetter);
    unseen(&mut root, &mut typesetter, &mut ids);
    drawn_state.popovers(
        Some(Parent::Window(&window)),
        place,
        1.0,
        held_at,
        &mut root,
        &display,
        &mut typesetter,
        &style,
    );
    assert_eq!(drawn_state.popups.len(), 1);
    assert_eq!(drawn_state.popups[0].deferred_touch, Some(finger));
    assert!(!drawn_state.popups[0].grabs);

    told.clear();
    let move_input = Input::Moved {
        by: finger,
        x: 80.0,
        y: 40.0,
    };
    let _ = drawn_state.fingers.take(
        &mut root,
        &move_input,
        held_at,
        held_at,
        &mut told,
        &mut lifts,
    );
    drawn_state.sync_deferred_popups(&mut root, &move_input, !lifts.is_empty(), &mut told);

    assert_eq!(lifts.len(), 1, "moving held finger must lift carried drag");
    assert_eq!(lifts[0].by, finger);
    assert!(drawn_state.popups.is_empty());
    assert!(told.contains(&FingerMenuMsg::Dismiss));

    drop(drawn_state);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

fn write_popup_configure(
    server: &mut std::os::unix::net::UnixStream,
    popup_id: u32,
    xdg_id: u32,
    size: (i32, i32),
    serial: &mut u32,
    token: Option<u32>,
) {
    use std::io::Write;

    let mut msg = Vec::with_capacity(48);
    if let Some(token) = token {
        msg.extend_from_slice(&popup_id.to_ne_bytes());
        msg.extend_from_slice(&((12_u32 << 16) | 2).to_ne_bytes());
        msg.extend_from_slice(&token.to_ne_bytes());
    }
    msg.extend_from_slice(&popup_id.to_ne_bytes());
    msg.extend_from_slice(&(24_u32 << 16).to_ne_bytes());
    msg.extend_from_slice(&0_i32.to_ne_bytes());
    msg.extend_from_slice(&0_i32.to_ne_bytes());
    msg.extend_from_slice(&size.0.to_ne_bytes());
    msg.extend_from_slice(&size.1.to_ne_bytes());
    msg.extend_from_slice(&xdg_id.to_ne_bytes());
    msg.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
    msg.extend_from_slice(&serial.to_ne_bytes());
    *serial += 1;
    let _ = server.write_all(&msg);
}

type RepositionLog = std::sync::Arc<std::sync::Mutex<Vec<u32>>>;

fn spawn_reposition_popup_stub() -> (
    std::os::unix::net::UnixStream,
    RepositionLog,
    RepositionLog,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex};

    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let tokens = Arc::new(Mutex::new(Vec::new()));
    let adjustments = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&tokens);
    let seen_adj = Arc::clone(&adjustments);
    let thread = std::thread::spawn(move || {
        let (mut reg_id, mut wm_base_id, mut serial) = (None, None, 1_u32);
        let (mut xdg_surfaces, mut positioners, mut popups): (Vec<u32>, Vec<u32>, Vec<(u32, u32)>) =
            (Vec::new(), Vec::new(), Vec::new());
        let (mut header, mut payload) = ([0_u8; 8], Vec::new());
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes(header[..4].try_into().expect("obj"));
            let word = u32::from_ne_bytes(header[4..8].try_into().expect("word"));
            let (size, opcode) = ((word >> 16) as usize, word & 0xFFFF);
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            if object == 1 && opcode == 1 && payload.len() >= 4 {
                let reg = u32::from_ne_bytes(payload[..4].try_into().expect("reg"));
                reg_id = Some(reg);
                super::write_wl_global(&mut server, reg, 1, "wl_compositor", 4);
                super::write_wl_global(&mut server, reg, 2, "xdg_wm_base", 3);
                super::write_wl_global(
                    &mut server,
                    reg,
                    3,
                    "meridian_canvas_manager_v1",
                    meridian_canvas::WIRE_PROTOCOL_VERSION,
                );
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                let cb = u32::from_ne_bytes(payload[..4].try_into().expect("cb"));
                let mut reply = Vec::with_capacity(24);
                reply.extend_from_slice(&cb.to_ne_bytes());
                reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                reply.extend_from_slice(&0_u32.to_ne_bytes());
                reply.extend_from_slice(&1_u32.to_ne_bytes());
                reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                reply.extend_from_slice(&cb.to_ne_bytes());
                let _ = server.write_all(&reply);
            } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
                let name = u32::from_ne_bytes(payload[..4].try_into().expect("name"));
                let new_id =
                    u32::from_ne_bytes(payload[payload.len() - 4..].try_into().expect("id"));
                if name == 2 {
                    wm_base_id = Some(new_id);
                }
            } else if Some(object) == wm_base_id && opcode == 1 && payload.len() >= 4 {
                positioners.push(u32::from_ne_bytes(payload[..4].try_into().expect("pos")));
            } else if Some(object) == wm_base_id && opcode == 2 && payload.len() >= 4 {
                xdg_surfaces.push(u32::from_ne_bytes(payload[..4].try_into().expect("xdg")));
            } else if positioners.contains(&object) && opcode == 5 && payload.len() >= 4 {
                let mask = u32::from_ne_bytes(payload[..4].try_into().expect("adj"));
                seen_adj.lock().expect("adj").push(mask);
            } else if xdg_surfaces.contains(&object) && opcode == 2 && payload.len() >= 4 {
                let popup_id = u32::from_ne_bytes(payload[..4].try_into().expect("popup"));
                popups.push((popup_id, object));
                write_popup_configure(&mut server, popup_id, object, (268, 200), &mut serial, None);
            } else if let Some(&(_, xdg_id)) = popups.iter().find(|&&(pid, _)| pid == object)
                && opcode == 2
                && payload.len() >= 8
            {
                let token = u32::from_ne_bytes(payload[4..8].try_into().expect("token"));
                seen.lock().expect("tokens").push(token);
                write_popup_configure(
                    &mut server,
                    object,
                    xdg_id,
                    (268, 64),
                    &mut serial,
                    Some(token),
                );
            }
        }
    });
    (client, tokens, adjustments, thread)
}

#[test]
fn size_changing_reposition_waits_for_repositioned_configure_before_drawing() {
    use crate::{
        app::Popup,
        display::Display,
        surface::{Parent, Placement, Showing, WindowOptions, WindowSurface},
    };
    use wayland_protocols::xdg::shell::client::xdg_positioner::ConstraintAdjustment;

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, tokens, adjustments, server) = spawn_reposition_popup_stub();
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let mut pop = dismissible_popover(1_u8, false);
    let initial = Placement {
        size: (268, 200),
        ..dummy_placement()
    };
    let popup = Popup::new(
        test_node_id(1),
        initial,
        &mut pop,
        (&display, Parent::Window(&window)),
        None,
        false,
    );
    display.roundtrip();
    assert_eq!(popup.surface.size(), Some((268, 200)));
    assert!(!popup.surface.awaiting_reposition());

    // Repositioning with a new size holds off draws until the paired repositioned+configure arrives.
    let collapsed = Placement {
        size: (268, 64),
        ..initial
    };
    popup.surface.reposition(collapsed, true, false);
    assert!(popup.surface.awaiting_reposition());
    display.roundtrip();
    assert!(!popup.surface.awaiting_reposition());
    assert_eq!(popup.surface.size(), Some((268, 64)));
    assert_eq!(*tokens.lock().expect("tokens"), vec![1]);

    // Anchor-only reposition does not block draws.
    let shifted = Placement {
        anchor: (12, 10, 40, 20),
        ..collapsed
    };
    popup.surface.reposition(shifted, false, true);
    assert!(!popup.surface.awaiting_reposition());
    display.roundtrip();
    assert_eq!(*tokens.lock().expect("tokens"), vec![1, 2]);

    let flip_bits = (ConstraintAdjustment::FlipX | ConstraintAdjustment::FlipY).bits();
    let slide_resize_bits = (ConstraintAdjustment::SlideX
        | ConstraintAdjustment::SlideY
        | ConstraintAdjustment::ResizeX
        | ConstraintAdjustment::ResizeY)
        .bits();
    let masks = adjustments.lock().expect("adj").clone();
    assert_eq!(masks.len(), 3);
    assert_ne!(masks[0] & flip_bits, 0, "initial open allows flipping");
    assert_eq!(
        masks[1], slide_resize_bits,
        "pinned resize reposition must withhold FlipX/FlipY while keeping slide and resize"
    );
    assert_ne!(
        masks[2] & flip_bits,
        0,
        "anchor-change reposition keeps flipping enabled"
    );

    drop(popup);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn shadow_room_measures_direct_root_and_transparent_single_child_wrapper() {
    use crate::{
        BoxShadow, Insets, View, WidgetLayout, WidgetLook,
        app::drawn::popup::shadow_room,
        empty, overlay,
        style::{Choices, Style, Tier},
        surface::{Room, WidgetMaterial},
        tree::Node,
    };

    let style = Style::new(Choices {
        glass: false,
        shadows: true,
        ..Choices::default()
    });
    let expected = Room {
        top: 12,
        right: 16,
        bottom: 20,
        left: 16,
    };
    let direct = Node::new(
        empty::<()>()
            .min_size(120.0, 80.0)
            .part(Tier::Card)
            .styled_in(&style),
    );
    assert_eq!(shadow_room(&direct), expected);

    let wrapped = Node::new(
        View::from(
            overlay![empty::<()>().min_size(120.0, 80.0).part(Tier::Card)].min_size(120.0, 400.0),
        )
        .styled_in(&style),
    );
    assert_eq!(shadow_room(&wrapped), expected);

    let margined = Node::new(
        View::from(overlay![
            empty::<()>()
                .min_size(120.0, 80.0)
                .box_shadow(BoxShadow {
                    offset: crate::canvas::Point { x: 0.0, y: 4.0 },
                    blur: 16.0,
                    spread: 0.0,
                    color: [0.0, 0.0, 0.0, 0.2],
                    inset: false,
                })
                .margin(Insets::all(12.0))
        ])
        .styled_in(&style),
    );
    assert_eq!(
        shadow_room(&margined),
        Room {
            top: 0,
            right: 4,
            bottom: 8,
            left: 4,
        }
    );
}

#[test]
fn shadow_room_reserves_outer_rim_gutter_without_shadows() {
    use crate::{
        View, WidgetLayout,
        app::drawn::popup::shadow_room,
        empty, label,
        menu::menu_card,
        overlay,
        style::{Choices, Style, Tier},
        surface::{Room, WidgetMaterial},
        tree::Node,
    };

    let style = Style::new(Choices {
        glass: false,
        shadows: false,
        ..Choices::default()
    });
    let expected = Room {
        top: 2,
        right: 2,
        bottom: 2,
        left: 2,
    };
    let direct_menu: Node<()> = Node::new(menu_card(label("Item")).styled_in(&style));
    assert_eq!(shadow_room(&direct_menu), expected);

    let direct_card = Node::new(
        empty::<()>()
            .min_size(120.0, 80.0)
            .part(Tier::Card)
            .styled_in(&style),
    );
    assert_eq!(shadow_room(&direct_card), expected);

    let wrapped_card = Node::new(
        View::from(
            overlay![empty::<()>().min_size(120.0, 80.0).part(Tier::Card)].min_size(120.0, 400.0),
        )
        .styled_in(&style),
    );
    assert_eq!(shadow_room(&wrapped_card), expected);
}

#[test]
fn popover_motion_presets_anchor_open_and_close_poses() {
    use meridian_canvas::{Channel, Edit, Point};
    use meridian_motion::MotionStyle;

    use crate::{
        app::drawn::popup_motion::{PopupMotion, popover_fade_pose, retire_popup_edits},
        view::Side,
    };

    let depth = popover_fade_pose(Side::Bottom, MotionStyle::DepthPeel, false);
    assert_eq!(
        (depth.scale, depth.offset, depth.turn, depth.lift),
        (Some(0.94), Point::default(), 0.0, 0.0)
    );

    let fan = popover_fade_pose(Side::Bottom, MotionStyle::MagneticFan, false);
    assert_eq!(
        (fan.scale, fan.offset),
        (Some(0.90), Point { x: 0.0, y: -8.0 })
    );
    assert!((fan.turn - 1.5).abs() < 1e-4);

    let lift = popover_fade_pose(Side::Bottom, MotionStyle::StackLift, false);
    assert_eq!(lift.offset, Point { x: 0.0, y: -10.0 });
    assert!((lift.lift - 4.0).abs() < 1e-4);

    assert_eq!(
        popover_fade_pose(Side::Top, MotionStyle::MagneticFan, false).offset,
        Point { x: 0.0, y: 8.0 }
    );
    assert!(!popover_fade_pose(Side::Bottom, MotionStyle::MagneticFan, true).is_active());

    let edits = retire_popup_edits(
        test_node_id(1),
        PopupMotion {
            close_pose: fan,
            root_origin: Point { x: 20.0, y: 20.0 },
            root_size: (180.0, 120.0),
            reduced: false,
            ..PopupMotion::default()
        },
        42,
    );
    assert!(edits.iter().any(|e| matches!(
        e,
        Edit::Animate(a) if a.channel == Channel::Opacity && a.target[0] == 0.0 && a.cookie == 42
    )));
    assert!(edits.iter().any(|e| matches!(
        e,
        Edit::Animate(a) if a.channel == Channel::Scale && (a.target[0] - 0.90).abs() < 1e-4
    )));
    assert!(edits.iter().any(|e| matches!(
        e,
        Edit::Animate(a) if a.channel == Channel::Turn && (a.target[0] - 1.5).abs() < 1e-4
    )));
}

#[test]
fn popover_transparent_wrapper_delegates_pose_and_reserves_motion_room() {
    use meridian_motion::{MotionStyle, Spring};

    use crate::{
        View, WidgetLayout, WidgetMotion,
        app::drawn::popup_motion::{popup_fade_for, popup_room},
        draw::Fade,
        empty, overlay,
        style::{Choices, Style, Tier},
        surface::WidgetMaterial,
        tree::Node,
        view::Side,
    };

    let style = Style::new(Choices {
        glass: false,
        shadows: true,
        ..Choices::default()
    });
    let wrapped = Node::new(
        View::from(
            overlay![
                empty::<()>()
                    .min_size(320.0, 240.0)
                    .part(Tier::Card)
                    .fade_pose(Spring::SWIFT, Some(0.94), 0.0, -16.0, 1.6)
                    .fade_lift(10.0)
            ]
            .min_size(320.0, 900.0),
        )
        .styled_in(&style),
    );
    let (fade, close_pose) =
        popup_fade_for(&wrapped, Side::Bottom, MotionStyle::MagneticFan, false);
    assert!(
        matches!(fade, Some(Fade::In(_, pose)) if !pose.is_active()),
        "transparent wrapper root must not scale/rotate itself when inner card owns fade_pose"
    );
    assert!(!close_pose.is_active());
    let base_room = crate::app::drawn::popup::shadow_room(&wrapped);
    let room = popup_room(
        &wrapped,
        close_pose,
        (320, 900),
        MotionStyle::MagneticFan,
        false,
    );
    assert!(
        room.top >= base_room.top + 16,
        "motion room must cover child card offset, tilt, and lift: base={base_room:?}, room={room:?}"
    );
    assert_eq!(
        popup_room(
            &wrapped,
            close_pose,
            (320, 900),
            MotionStyle::MagneticFan,
            true
        ),
        base_room,
        "reduced motion adds zero extra popup room"
    );
}

#[test]
fn effective_side_flips_on_compositor_placement_and_tall_room_matches_descendant_spring() {
    use meridian_motion::{MotionStyle, Spring};

    use crate::{
        View, WidgetLayout, WidgetMotion,
        app::drawn::popup_motion::{effective_side, popup_fade_for, popup_room},
        draw::Fade,
        empty, overlay,
        style::{Choices, Style, Tier},
        surface::WidgetMaterial,
        tree::Node,
        view::Side,
    };

    let anchor = (100, 400, 40, 24);
    assert_eq!(effective_side(Side::Bottom, anchor, None), Side::Bottom);
    assert_eq!(
        effective_side(Side::Bottom, anchor, Some((100, 200, 160, 180))),
        Side::Top
    );
    assert_eq!(
        effective_side(Side::Top, anchor, Some((100, 430, 160, 180))),
        Side::Bottom
    );
    assert_eq!(
        effective_side(Side::Right, anchor, Some((10, 400, 80, 120))),
        Side::Left
    );
    assert_eq!(
        effective_side(Side::Left, anchor, Some((150, 400, 80, 120))),
        Side::Right
    );

    let style = Style::new(Choices {
        glass: false,
        shadows: true,
        ..Choices::default()
    });
    let wrapped = Node::new(
        View::from(
            overlay![
                empty::<()>()
                    .min_size(320.0, 240.0)
                    .part(Tier::Card)
                    .fade_pose(Spring::SMOOTH, Some(0.94), 0.0, -16.0, 1.6)
                    .fade_lift(10.0)
            ]
            .min_size(320.0, 900.0),
        )
        .styled_in(&style),
    );
    let (fade, close_pose) =
        popup_fade_for(&wrapped, Side::Bottom, MotionStyle::MagneticFan, false);
    assert!(
        matches!(fade, Some(Fade::In(spring, _)) if spring == Spring::SMOOTH),
        "transparent wrapper root opacity spring must match inner card fade_pose spring: {fade:?}"
    );
    let medium_room = popup_room(
        &wrapped,
        close_pose,
        (320, 480),
        MotionStyle::MagneticFan,
        false,
    );
    let tall_room = popup_room(
        &wrapped,
        close_pose,
        (320, 900),
        MotionStyle::MagneticFan,
        false,
    );
    assert!(
        tall_room.left > medium_room.left && tall_room.top > medium_room.top,
        "tall rotated/lifted popup must not cap motion room at 480 px: medium={medium_room:?}, tall={tall_room:?}"
    );
}

#[test]
fn retire_popup_edits_animates_inner_child_card_on_transparent_wrapper() {
    use meridian_canvas::{Channel, Curve, Edit, Point};
    use meridian_motion::Spring;

    use crate::{
        app::drawn::popup_motion::{ChildClosePose, PopupMotion, retire_popup_edits},
        view::FadePose,
    };

    let child_pose = FadePose {
        scale: Some(0.94),
        offset: Point { x: 0.0, y: -16.0 },
        turn: 1.6,
        lift: 0.0,
    };
    let edits = retire_popup_edits(
        test_node_id(1),
        PopupMotion {
            close_pose: FadePose::default(),
            close_spring: Spring::SMOOTH,
            child_close: Some(ChildClosePose {
                node: test_node_id(2),
                pose: child_pose,
                origin: Point { x: 10.0, y: 12.0 },
                size: (320.0, 240.0),
            }),
            root_origin: Point::default(),
            root_size: (320.0, 900.0),
            reduced: false,
        },
        77,
    );
    let smooth = Spring::SMOOTH.response as f32;
    assert!(edits.iter().any(|e| matches!(
        e,
        Edit::Animate(a)
            if a.node == test_node_id(1)
                && a.channel == Channel::Opacity
                && a.cookie == 77
                && matches!(a.curve, Curve::Spring { response } if (response - smooth).abs() < 1e-4)
    )));
    assert!(edits.iter().any(|e| matches!(
        e,
        Edit::Animate(a)
            if a.node == test_node_id(2)
                && a.channel == Channel::Turn
                && (a.target[0] - 1.6).abs() < 1e-4
    )));
    assert!(!edits.iter().any(|e| matches!(
        e,
        Edit::Animate(a) if a.node == test_node_id(1) && a.channel == Channel::Turn
    )));
}

#[test]
fn shown_fading_surface_emits_fade_in_once_and_resets_on_hide_and_come_back() {
    use meridian_motion::Spring;

    use crate::{
        Display,
        app::{Drawn, surface::Fading},
        draw::Fade,
        empty,
        surface::{WindowOptions, WindowSurface},
        tree::Node,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_glass_popup_stub(None, None);
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let mut shown = test_window_shown(window, Node::new(empty::<()>()), Drawn::default());
    shown.fading = Some(Fading {
        spring: Spring::QUICK,
        zoom: Some(0.95),
        coming: true,
    });

    assert!(
        matches!(shown.fade_for(), Some(Fade::In(_, _))),
        "first draw of a fading surface must emit Fade::In"
    );
    shown.faded_in = true;
    assert!(
        shown.fade_for().is_none(),
        "steady redraws after first draw must pass None so subtree_clean stays active"
    );

    let mut told = Vec::new();
    shown.hide(true, &mut told);
    assert!(!shown.faded_in);
    assert!(matches!(shown.fade_for(), Some(Fade::Gone(_))));

    shown.hide(false, &mut told);
    assert!(!shown.faded_in);
    assert!(
        matches!(shown.fade_for(), Some(Fade::In(_, _))),
        "re-showing after hide must re-arm Fade::In"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoverMsg {
    Bar(bool),
    Anchor(bool),
    Sibling(bool),
    SubTrigger(bool),
    Picked,
    Dismissed,
}

fn take_turn<M: Clone + 'static>(
    drawn_state: &mut crate::app::Drawn,
    root: &mut crate::tree::Node<M>,
    inputs: Vec<(crate::seat::Input, std::time::Instant)>,
    now: std::time::Instant,
) -> Vec<M> {
    let showing = super::FakeShowing::new(inputs);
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
    told
}

fn open_test_hover_popover(
    display: &crate::display::Display,
    window: &crate::surface::WindowSurface,
) -> (
    crate::tree::Node<HoverMsg>,
    crate::app::Drawn,
    meridian_canvas::NodeId,
) {
    use crate::{
        WidgetInput, WidgetLayout,
        app::{Drawn, Popup},
        draw::drawn,
        surface::Parent,
        view::{Align, Side, empty},
    };

    let bar = crate::row![
        empty()
            .min_size(60.0, 40.0)
            .on_hover(HoverMsg::Anchor)
            .popover_on_press_lazy(
                Side::Bottom,
                || {
                    empty()
                        .min_size(80.0, 60.0)
                        .on_hover(HoverMsg::SubTrigger)
                        .on_press(HoverMsg::Picked)
                        .popover_on_press_lazy(Side::Right, || empty().min_size(60.0, 40.0), None)
                },
                Some(HoverMsg::Dismissed),
            ),
        empty().min_size(60.0, 40.0).on_hover(HoverMsg::Sibling),
    ]
    .align(Align::Start, Align::Start)
    .on_hover(HoverMsg::Bar);
    let mut root = drawn(crate::overlay![bar].expand(), 240.0, 200.0);
    let anchor = crate::input::id_of(&root.children[0].children[0]).expect("anchor id");
    assert!(root.open_popover(anchor, false));
    let popover = crate::app::drawn::popover(&mut root, anchor).expect("opened popover");
    let mut drawn_state = Drawn::default();
    drawn_state.popups.push(Popup::new(
        anchor,
        dummy_placement(),
        popover,
        (display, Parent::Window(window)),
        None,
        false,
    ));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    popover.root.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 60.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut popover.root, &mut typesetter, &mut ids);
    (root, drawn_state, anchor)
}

fn pointer_moved(
    x: f32,
    y: f32,
    now: std::time::Instant,
) -> (crate::seat::Input, std::time::Instant) {
    (
        crate::seat::Input::Moved {
            by: crate::view::Finger::Pointer,
            x,
            y,
        },
        now,
    )
}

fn escape_key(now: std::time::Instant) -> (crate::seat::Input, std::time::Instant) {
    (
        crate::seat::Input::Key(crate::view::Keystroke {
            keysym: crate::view::Keysym::Escape,
            plain: crate::view::Keysym::Escape,
            text: String::new(),
            modifiers: crate::view::Modifiers::default(),
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: None,
        }),
        now,
    )
}

#[test]
fn anchored_popover_preserves_parent_hover_continuity_and_clears_on_leave_or_close() {
    use std::time::Instant;

    use crate::{
        display::Display,
        seat::Input,
        surface::{Showing, WindowOptions, WindowSurface},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _grabs, server) = spawn_popup_stub_server();
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let now = Instant::now();
    let (mut root, mut drawn_state, _) = open_test_hover_popover(&display, &window);

    let entered = take_turn(
        &mut drawn_state,
        &mut root,
        vec![pointer_moved(20.0, 20.0, now)],
        now,
    );
    assert_eq!(entered, vec![HoverMsg::Bar(true), HoverMsg::Anchor(true)]);

    // Move pointer directly from parent surface into the anchored popup.
    drawn_state.popups[0]
        .surface
        .put_back(vec![pointer_moved(15.0, 15.0, now)]);
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, vec![(Input::Left, now)], now),
        vec![HoverMsg::SubTrigger(true)],
        "moving into an anchored popover must not emit spurious on_hover(false) on bar or anchor"
    );

    // Move back from popup to sibling inside bar: bar stays hovered without flicker.
    drawn_state.popups[0]
        .surface
        .put_back(vec![(Input::Left, now)]);
    assert_eq!(
        take_turn(
            &mut drawn_state,
            &mut root,
            vec![pointer_moved(80.0, 20.0, now)],
            now,
        ),
        vec![
            HoverMsg::Sibling(true),
            HoverMsg::SubTrigger(false),
            HoverMsg::Anchor(false),
        ]
    );

    // Re-enter popup from sibling, then leave popup outside bar.
    drawn_state.popups[0]
        .surface
        .put_back(vec![pointer_moved(20.0, 20.0, now)]);
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, vec![(Input::Left, now)], now),
        vec![
            HoverMsg::SubTrigger(true),
            HoverMsg::Anchor(true),
            HoverMsg::Sibling(false),
        ]
    );
    drawn_state.popups[0]
        .surface
        .put_back(vec![(Input::Left, now)]);
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, Vec::new(), now),
        vec![
            HoverMsg::SubTrigger(false),
            HoverMsg::Bar(false),
            HoverMsg::Anchor(false),
        ]
    );

    // Re-enter popup, then close popup via Escape with pointer outside bar.
    drawn_state.popups[0]
        .surface
        .put_back(vec![pointer_moved(20.0, 20.0, now)]);
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, Vec::new(), now),
        vec![
            HoverMsg::SubTrigger(true),
            HoverMsg::Bar(true),
            HoverMsg::Anchor(true),
        ]
    );
    drawn_state.popups[0]
        .surface
        .put_back(vec![escape_key(now)]);
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, Vec::new(), now),
        vec![
            HoverMsg::Dismissed,
            HoverMsg::Bar(false),
            HoverMsg::Anchor(false),
        ]
    );

    drop(drawn_state);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn nested_popup_and_desktop_leave_and_retire_maintain_accurate_parent_hover() {
    use std::time::Instant;

    use crate::{
        app::Popup,
        display::Display,
        seat::Input,
        surface::{Parent, Showing, WindowOptions, WindowSurface},
        view::Finger,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _grabs, server) = spawn_popup_stub_server();
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);
    let now = Instant::now();
    let (mut root, mut drawn_state, anchor) = open_test_hover_popover(&display, &window);

    // Leaving parent to desktop (popup never gets pointer) clears hover immediately.
    let _ = take_turn(
        &mut drawn_state,
        &mut root,
        vec![(
            Input::Moved {
                by: Finger::Pointer,
                x: 20.0,
                y: 20.0,
            },
            now,
        )],
        now,
    );
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, vec![(Input::Left, now)], now),
        vec![HoverMsg::Bar(false), HoverMsg::Anchor(false)]
    );

    // Open a nested child popup inside the first popup and move pointer into it.
    let parent_popover = crate::app::drawn::popover(&mut root, anchor).expect("parent popover");
    let child_anchor = crate::input::id_of(&parent_popover.root).expect("child anchor");
    assert!(parent_popover.root.open_popover(child_anchor, false));
    let child_popover =
        crate::app::drawn::popover(&mut parent_popover.root, child_anchor).expect("child popover");
    let child_popup = Popup::new(
        child_anchor,
        dummy_placement(),
        child_popover,
        (&display, Parent::Popup(&drawn_state.popups[0].surface)),
        None,
        false,
    );
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    child_popover.root.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 60.0,
            height: 40.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut child_popover.root, &mut typesetter, &mut ids);
    drawn_state.popups[0].drawn.popups.push(child_popup);

    drawn_state.popups[0].drawn.popups[0]
        .surface
        .put_back(vec![(
            Input::Moved {
                by: Finger::Pointer,
                x: 10.0,
                y: 10.0,
            },
            now,
        )]);
    assert_eq!(
        take_turn(&mut drawn_state, &mut root, Vec::new(), now),
        vec![
            HoverMsg::SubTrigger(true),
            HoverMsg::Bar(true),
            HoverMsg::Anchor(true),
        ],
        "pointer inside nested child popup keeps both parent popup trigger and grandparent bar hovered"
    );

    // Retiring popups (as when a controlled popover unmounts) clears hover cleanly
    // and requests another frame so visual hover state repaints immediately.
    drawn_state.popups.clear();
    let mut retired_told = Vec::new();
    assert!(
        drawn_state.sync_popup_hover_tree(&mut root, &mut retired_told),
        "clearing retired popup hover must signal a redraw"
    );
    assert_eq!(
        retired_told,
        vec![HoverMsg::Bar(false), HoverMsg::Anchor(false)]
    );
    let mut steady_told = Vec::new();
    assert!(
        !drawn_state.sync_popup_hover_tree(&mut root, &mut steady_told),
        "steady-state sync_popup_hover_tree must return false"
    );
    assert_eq!(steady_told, Vec::<HoverMsg>::new());

    drop(drawn_state);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}
