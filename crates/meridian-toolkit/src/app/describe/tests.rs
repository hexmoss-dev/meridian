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
