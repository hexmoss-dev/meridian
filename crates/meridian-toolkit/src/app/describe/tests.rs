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
        resolve_window_size((1920, 1080), picked, min, max, fixed.resizable),
        (420, 560)
    );
    assert_eq!(
        resolve_window_size((180, 120), picked, min, max, fixed.resizable),
        (420, 560)
    );

    let bounded = WindowOptions::new()
        .size(360, 300)
        .min_size(180, 120)
        .max_size(500, 400);
    let (min, max) = limits(&bounded, &mut root, &mut typesetter);
    let picked = chosen(&bounded, min, &mut root, &mut typesetter);
    assert_eq!(
        resolve_window_size((1920, 1080), picked, min, max, bounded.resizable),
        (500, 400)
    );
    assert_eq!(
        resolve_window_size((360, 300), picked, min, max, bounded.resizable),
        (360, 300)
    );

    let free = WindowOptions::new().size(600, 400);
    let (min, max) = limits(&free, &mut root, &mut typesetter);
    let picked = chosen(&free, min, &mut root, &mut typesetter);
    assert_eq!(
        resolve_window_size((1920, 1080), picked, min, max, free.resizable),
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
