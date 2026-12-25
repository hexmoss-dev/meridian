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
            },
        ),
        (
            2_u8,
            crate::draw::Pace {
                speed: 1.5,
                reduced: true,
            },
        ),
        (
            3_u8,
            crate::draw::Pace {
                speed: f64::INFINITY,
                reduced: false,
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
