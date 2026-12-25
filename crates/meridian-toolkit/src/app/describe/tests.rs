use super::*;

#[test]
fn leave_preserves_shown_allocation_when_no_surface_left() {
    let mut shown: Vec<Shown<()>> = Vec::with_capacity(4);
    let ptr = shown.as_ptr();
    let cap = shown.capacity();
    let mut told = Vec::new();

    assert!(!leave(&mut shown, &mut told));
    assert_eq!(told, []);
    assert_eq!(shown.as_ptr(), ptr);
    assert_eq!(shown.capacity(), cap);
}

#[test]
fn limits_lock_both_axes_when_not_resizable_and_clamp_max_size() {
    use crate::{WidgetLayout, view::empty};

    let mut typesetter = Typesetter::default();
    let mut root = Node::new(empty::<()>().min_size(200.0, 150.0));

    let fixed = WindowOptions::new().size(420, 560).resizable(false);
    assert_eq!(
        limits(&fixed, &mut root, &mut typesetter),
        ((420, 560), (420, 560))
    );

    let auto_fixed = WindowOptions::new().resizable(false);
    assert_eq!(
        limits(&auto_fixed, &mut root, &mut typesetter),
        ((200, 150), (200, 150))
    );

    let bounded = WindowOptions::new()
        .size(900, 700)
        .min_size(180, 120)
        .max_size(500, 400);
    let (min, max) = limits(&bounded, &mut root, &mut typesetter);
    assert_eq!((min, max), ((180, 120), (500, 400)));
    assert_eq!(
        chosen(&bounded, min, &mut root, &mut typesetter),
        (500, 400)
    );
}

#[test]
fn resolve_window_size_clamps_configured_size_to_fixed_and_max_limits() {
    use crate::{WidgetLayout, view::empty};

    let mut typesetter = Typesetter::default();
    let mut root = Node::new(empty::<()>().min_size(200.0, 150.0));

    let fixed = WindowOptions::new().size(420, 560).resizable(false);
    let (min, max) = limits(&fixed, &mut root, &mut typesetter);
    let picked = chosen(&fixed, min, &mut root, &mut typesetter);
    assert_eq!(
        resolve_window_size((1920, 1080), picked, min, max, false),
        (420, 560)
    );
    assert_eq!(
        resolve_window_size((180, 120), picked, min, max, false),
        (420, 560)
    );

    let bounded = WindowOptions::new()
        .size(360, 300)
        .min_size(180, 120)
        .max_size(500, 400);
    let (min, max) = limits(&bounded, &mut root, &mut typesetter);
    let picked = chosen(&bounded, min, &mut root, &mut typesetter);
    assert_eq!(
        resolve_window_size((1920, 1080), picked, min, max, false),
        (500, 400)
    );
    assert_eq!(
        resolve_window_size((360, 300), picked, min, max, false),
        (360, 300)
    );

    let free = WindowOptions::new().size(600, 400);
    let (min, max) = limits(&free, &mut root, &mut typesetter);
    let picked = chosen(&free, min, &mut root, &mut typesetter);
    assert_eq!(
        resolve_window_size((1920, 1080), picked, min, max, false),
        (1920, 1080)
    );
}

#[test]
fn describe_keeps_unfocused_style_override_on_kept_surface_popups() {
    use std::rc::Rc;

    use meridian_style::{Choices, Scheme, Tier};

    use crate::{
        WidgetLayout,
        app::window,
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        view::{empty, widget::material::app_part},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let (asked, _heard) = async_channel::unbounded();
    let mut typesetter = Typesetter::default();
    let mut shown = Vec::new();
    let mut told: Vec<()> = Vec::new();

    let focused = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        glass_apps_active_only: true,
        ..Choices::default()
    });
    let unfocused = Rc::new(Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: false,
        glass_apps_active_only: true,
        ..Choices::default()
    }));

    let build_surface = || {
        let popup = empty::<()>()
            .min_size(80.0, 40.0)
            .styled(|look, style| app_part(look, style, Tier::Menu, style.floating));
        let anchor = empty::<()>()
            .min_size(40.0, 20.0)
            .popover(Side::Bottom, popup);
        let mut surface = window("unfocused-win", WindowOptions::new().size(400, 300), anchor)
            .with_style_override(Rc::clone(&unfocused));
        surface.in_style_defer_popovers(&unfocused);
        surface
    };

    // Initial describe builds the surface and retains style_override.
    assert!(describe(
        &display,
        &asked,
        &mut shown,
        vec![build_surface()],
        &focused,
        &mut typesetter,
        &mut told,
    ));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].style_override.as_deref(), Some(unfocused.as_ref()));
    assert_eq!(shown[0].effective_base_style(&focused, None), *unfocused);
    let initial_popover = shown[0].root.popover.as_deref().expect("initial popover");
    assert!(initial_popover.root.look.glass.is_none());

    // Subsequent describe on the kept surface must keep unfocused popup styling.
    assert!(!describe(
        &display,
        &asked,
        &mut shown,
        vec![build_surface()],
        &focused,
        &mut typesetter,
        &mut told,
    ));
    assert_eq!(shown[0].style_override.as_deref(), Some(unfocused.as_ref()));
    let kept_popover = shown[0].root.popover.as_deref().expect("kept popover");
    assert!(
        kept_popover.root.look.glass.is_none(),
        "kept unfocused window popover must not inherit focused app_glass"
    );
    assert_eq!(
        kept_popover.root.look.fill,
        Some(unfocused.floating.background.into())
    );

    drop((shown, display));
    server.join().expect("server thread");
}

#[test]
fn limits_with_request_and_chosen_for_size_clamp_and_handle_zero_axes() {
    use crate::{WidgetLayout, view::empty};

    let mut typesetter = Typesetter::default();
    let mut root = Node::new(empty::<()>().min_size(220.0, 140.0));

    let resizable = WindowOptions::new()
        .size(640, 480)
        .min_size(320, 240)
        .max_size(900, 700);
    let (min, max) = limits_with_request(&resizable, Some((1200, 100)), &mut root, &mut typesetter);
    assert_eq!((min, max), ((320, 240), (900, 700)));
    assert_eq!(
        chosen_for_size(
            (1200, 100),
            resizable.max_size,
            min,
            &mut root,
            &mut typesetter
        ),
        (900, 240),
        "requested size must clamp to [min_size, max_size]"
    );
    assert_eq!(
        chosen_for_size(
            (500, 0),
            resizable.max_size,
            min,
            &mut root,
            &mut typesetter
        ),
        (500, 240),
        "zero axis falls back to natural height clamped to min_size"
    );

    let fixed = WindowOptions::new()
        .size(400, 300)
        .min_size(300, 200)
        .max_size(700, 500)
        .resizable(false);
    let (fixed_min, fixed_max) =
        limits_with_request(&fixed, Some((800, 150)), &mut root, &mut typesetter);
    assert_eq!(fixed_min, (700, 200));
    assert_eq!(fixed_max, (700, 200));
    assert_eq!(
        chosen_for_size(
            (800, 150),
            fixed.max_size,
            fixed_min,
            &mut root,
            &mut typesetter
        ),
        (700, 200)
    );
}

#[test]
fn reconcile_window_resize_preserves_request_on_focus_configure_and_yields_to_external_or_constrained()
 {
    let mut requested = Some(RequestedWindowSize {
        size: (720, 480),
        over_serial: Some(1),
        resolved: Some((720, 480)),
    });

    // Floating configure with (0, 0) preserves the programmatic resize.
    assert_eq!(
        reconcile_window_resize(&mut requested, Some((0, 0)), Some(2), false),
        Some((720, 480))
    );

    // Same configure serial still holding the pre-resize size does not snap the window back.
    assert_eq!(
        reconcile_window_resize(&mut requested, Some((480, 480)), Some(1), false),
        Some((720, 480))
    );

    // Compositor echoing the resized dimensions updates over_serial and keeps stability.
    assert_eq!(
        reconcile_window_resize(&mut requested, Some((720, 480)), Some(3), false),
        Some((720, 480))
    );
    assert_eq!(requested.map(|r| r.over_serial), Some(Some(3)));

    // A genuine external configure with a new size clears the programmatic request.
    assert_eq!(
        reconcile_window_resize(&mut requested, Some((900, 600)), Some(4), false),
        None
    );
    assert!(requested.is_none());

    // Maximized, fullscreen, tiled, or interactively resizing windows clear any request.
    let mut constrained = Some(RequestedWindowSize {
        size: (600, 400),
        over_serial: None,
        resolved: Some((600, 400)),
    });
    assert_eq!(
        reconcile_window_resize(&mut constrained, Some((0, 0)), Some(5), true),
        None
    );
    assert!(constrained.is_none());
}

#[test]
fn reconcile_window_resize_honors_new_compositor_configure_matching_prior_size() {
    let mut requested = Some(RequestedWindowSize {
        size: (360, 500),
        over_serial: Some(1),
        resolved: Some((360, 500)),
    });

    // While serial 1 is still current, the programmatic resize overrides (360, 720).
    assert_eq!(
        reconcile_window_resize(&mut requested, Some((360, 720)), Some(1), false),
        Some((360, 500))
    );

    // A newer configure serial asking for (360, 720) clears the request so (360, 720) is adopted.
    assert_eq!(
        reconcile_window_resize(&mut requested, Some((360, 720)), Some(2), false),
        None
    );
    assert!(requested.is_none());
}

#[test]
fn classify_layout_tiled_distinguishes_tiling_from_shadow_suppression_and_unmaximize() {
    use crate::surface::{ConfigureTransition, WindowState, classify_layout_tiled};

    let floating = WindowState::default();
    let maximized = WindowState {
        maximized: true,
        ..WindowState::default()
    };

    // Compositor without shadow-tiled suppression treats tiled state directly as layout-tiled.
    assert!(classify_layout_tiled(ConfigureTransition {
        tiled: true,
        shadow_tiled: false,
        prev_layout_tiled: false,
        prev_window: floating,
        next_window: floating,
        prev_resizing: false,
        next_resizing: false,
        prev_size: Some((0, 0)),
        next_size: (640, 720),
    }));

    // Shadow-tiled floating window with (0, 0) stays floating.
    assert!(!classify_layout_tiled(ConfigureTransition {
        tiled: true,
        shadow_tiled: true,
        prev_layout_tiled: false,
        prev_window: floating,
        next_window: floating,
        prev_resizing: false,
        next_resizing: false,
        prev_size: Some((0, 0)),
        next_size: (0, 0),
    }));

    // Shadow-tiled window restored from maximize stays floating even with non-zero saved size.
    assert!(!classify_layout_tiled(ConfigureTransition {
        tiled: true,
        shadow_tiled: true,
        prev_layout_tiled: false,
        prev_window: maximized,
        next_window: floating,
        prev_resizing: false,
        next_resizing: false,
        prev_size: Some((942, 622)),
        next_size: (320, 240),
    }));

    // Repeated focus configure after unmaximize keeps floating classification.
    assert!(!classify_layout_tiled(ConfigureTransition {
        tiled: true,
        shadow_tiled: true,
        prev_layout_tiled: false,
        prev_window: floating,
        next_window: floating,
        prev_resizing: false,
        next_resizing: false,
        prev_size: Some((320, 240)),
        next_size: (320, 240),
    }));

    // Shadow-tiled floating window given a fresh non-zero tile configure becomes layout-tiled.
    assert!(classify_layout_tiled(ConfigureTransition {
        tiled: true,
        shadow_tiled: true,
        prev_layout_tiled: false,
        prev_window: floating,
        next_window: floating,
        prev_resizing: false,
        next_resizing: false,
        prev_size: Some((0, 0)),
        next_size: (470, 622),
    }));
}

#[test]
fn resolve_window_size_enforces_min_when_max_is_zero() {
    assert_eq!(
        resolve_window_size((360, 307), (480, 720), (360, 349), (0, 0), false),
        (360, 349),
        "floating window must enforce min_size even when max_size is cleared"
    );
    assert_eq!(
        resolve_window_size((1262, 782), (480, 307), (360, 307), (0, 307), true),
        (1262, 782),
        "constrained window must obey compositor configure without clamping to max_size"
    );
}

#[test]
fn anchored_popover_clamps_within_parent_window_edges() {
    use crate::{
        WidgetLayout,
        view::{Align, empty},
    };

    let mut typesetter = Typesetter::default();
    let mut right_node = Node::new(
        empty::<()>()
            .min_size(34.0, 34.0)
            .popover(Side::Bottom, empty().min_size(160.0, 96.0)),
    );
    let right_popover = right_node.popover.as_deref_mut().expect("popover");
    let right = placement(
        right_popover,
        (434, 200, 34, 34),
        (480, 720),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!(
        right.align,
        Align::End,
        "centered popover near right edge must align to end inside parent window"
    );
    assert_eq!(right.offset, (0, 0));

    let mut left_node = Node::new(
        empty::<()>()
            .min_size(34.0, 34.0)
            .popover(Side::Bottom, empty().min_size(160.0, 96.0)),
    );
    let left_popover = left_node.popover.as_deref_mut().expect("popover");
    let left = placement(
        left_popover,
        (12, 200, 34, 34),
        (480, 720),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!(
        left.align,
        Align::Start,
        "centered popover near left edge must align to start inside parent window"
    );
    assert_eq!(left.offset, (0, 0));
}

#[test]
fn anchored_popover_skips_parent_clamp_for_non_window_surfaces() {
    use crate::{
        WidgetLayout,
        view::{Align, empty},
    };

    let mut typesetter = Typesetter::default();
    let mut node = Node::new(
        empty::<()>()
            .min_size(48.0, 28.0)
            .popover(Side::Bottom, empty().min_size(404.0, 320.0)),
    );
    let popover = node.popover.as_deref_mut().expect("popover");
    let layer = placement(
        popover,
        (904, 4, 48, 28),
        (960, 36),
        &mut typesetter,
        false,
        false,
    );
    assert_eq!(
        layer.align,
        Align::Center,
        "layer popovers rely on compositor output sliding without parent-width clamping"
    );
    assert_eq!(layer.offset, (0, 0));
}
