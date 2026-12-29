use super::RecordingShowing;

#[test]
fn lazy_list_builder_can_borrow_display_pictures_and_resolves_file_aspect_fit_in_draw() {
    use std::{cell::Cell, path::PathBuf, rc::Rc};

    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        Align, WidgetLayout,
        app::{Drawn, On},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        surface::{WindowOptions, WindowSurface},
        tree::{Node, Place},
        view::{Axis, View, fitted_picture, lazy_list, scroll},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let photo = PathBuf::from("/cached-lazy-photo.png");
    let kept_path = PathBuf::from("/transient-kept.png");
    display.shared().pictures.borrow_mut().insert_test_read(
        display.connection(),
        &photo,
        (1600, 800),
    );
    display.shared().pictures.borrow_mut().insert_test_read(
        display.connection(),
        &kept_path,
        (64, 64),
    );

    let options = WindowOptions::default().size(440, 320);
    let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    let builder_display = display.clone();
    let builder_photo = photo.clone();
    let builder_kept = kept_path.clone();
    let queried_size = Rc::new(Cell::new(None));
    let queried_out = Rc::clone(&queried_size);
    let list = scroll(
        Axis::Down,
        lazy_list(1, 140.0, move |_| {
            queried_out.set(builder_display.picture_size(&builder_photo));
            let kept = builder_display.read_picture(&builder_kept, |_| {});
            drop(kept);
            fitted_picture(&builder_photo)
                .aspect_fit(280.0, 320.0)
                .align(Align::Start, Align::Start)
        }),
    );
    let mut root = Node::new(View::<()>::from(list));
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 320.0,
    };
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let on = On {
        surface: &window,
        parent: None,
        size: (440, 320),
        content: area,
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: true,
        snap_glass_ink: false,
    };
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &style,
    );

    assert_eq!(queried_size.get(), Some((1600, 800)));
    let pic = &root.children[0].children[0];
    assert_eq!(
        (pic.place.width, pic.place.height),
        (280.0, 140.0),
        "newly materialized lazy_list file picture must sync and allocate on first draw"
    );

    drop(drawn);
    drop(root);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn lazy_list_multi_row_file_aspect_fit_converges_without_evicting_top_rows() {
    use std::path::PathBuf;

    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        Align, WidgetLayout,
        app::{Drawn, On},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        surface::{WindowOptions, WindowSurface},
        tree::{Node, Place, Shown},
        view::{Axis, View, fitted_picture, lazy_list, scroll},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let photo = PathBuf::from("/cached-multi-row.png");
    display.shared().pictures.borrow_mut().insert_test_read(
        display.connection(),
        &photo,
        (1600, 800),
    );

    let options = WindowOptions::default().size(440, 320);
    let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    let row_photo = photo.clone();
    let list = scroll(
        Axis::Down,
        lazy_list(10, 140.0, move |_| {
            fitted_picture(&row_photo)
                .aspect_fit(280.0, 320.0)
                .align(Align::Start, Align::Start)
        }),
    );
    let mut root = Node::new(View::<()>::from(list));
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 320.0,
    };
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let on = On {
        surface: &window,
        parent: None,
        size: (440, 320),
        content: area,
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: true,
        snap_glass_ink: false,
    };
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &style,
    );

    let lazy_node = &root.children[0];
    let Shown::LazyList(lazy) = &lazy_node.shown else {
        panic!("expected LazyList");
    };
    assert_eq!(
        lazy.built.first().copied(),
        Some(0),
        "top row must not be evicted before aspect sync: built={:?}",
        lazy.built
    );
    assert!(lazy.built.len() >= 3);
    for (slot, row_node) in lazy_node.children.iter().enumerate() {
        assert_eq!(
            (row_node.place.width, row_node.place.height),
            (280.0, 140.0),
            "materialized row {slot} must converge to resolved aspect_fit size"
        );
        assert_eq!(row_node.place.y, slot as f32 * 140.0);
    }

    drop(drawn);
    drop(root);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn narrow_responsive_does_not_pin_or_decode_hidden_wide_file_picture() {
    use std::path::PathBuf;

    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        Align, WidgetLayout,
        app::{Drawn, On},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        surface::{WindowOptions, WindowSurface},
        tree::{Node, Place},
        view::{View, fitted_picture, responsive},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let narrow_photo = PathBuf::from("/narrow-photo.png");
    let cached_wide = PathBuf::from("/cached-wide-photo.png");
    let uncached_wide = PathBuf::from("/uncached-wide-photo.png");
    display.shared().pictures.borrow_mut().insert_test_read(
        display.connection(),
        &narrow_photo,
        (800, 400),
    );
    display.shared().pictures.borrow_mut().insert_test_read(
        display.connection(),
        &cached_wide,
        (1600, 800),
    );

    let options = WindowOptions::default().size(400, 300);
    let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    let view: View<()> = responsive(
        600.0,
        fitted_picture(&narrow_photo)
            .aspect_fit(200.0, 200.0)
            .align(Align::Start, Align::Start),
        crate::column![
            fitted_picture(&cached_wide).aspect_fit(400.0, 300.0),
            fitted_picture(&uncached_wide).aspect_fit(400.0, 300.0),
        ],
    );
    let mut root = Node::new(view);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let on = On {
        surface: &window,
        parent: None,
        size: (400, 300),
        content: Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        },
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: true,
        snap_glass_ink: false,
    };
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &style,
    );

    let narrow_child = &root.children[0];
    assert_eq!(
        (narrow_child.place.width, narrow_child.place.height),
        (200.0, 100.0)
    );
    let pictures = display.shared().pictures.borrow();
    assert_eq!(pictures.shown_count(&narrow_photo), 1);
    assert_eq!(
        pictures.shown_count(&cached_wide),
        0,
        "hidden wide responsive branch picture must not be pinned"
    );
    assert!(
        !pictures.has_entry(&uncached_wide),
        "hidden wide responsive branch picture must not start decoding"
    );
    drop(pictures);

    drop(drawn);
    drop(root);
    drop(window);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn content_sized_surface_growth_keeps_animated_sibling_translations() {
    use meridian_canvas::{Channel, Edit};
    use meridian_motion::Spring;
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        Widget, WidgetLayout, WidgetMotion,
        app::{Drawn, On},
        column,
        display::Display,
        empty,
        focus::touch_tests::spawn_loupe_stub_server,
        tree::{Node, Place},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let showing = RecordingShowing::new(&display);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();

    let one: crate::View<()> = column![
        empty()
            .min_size(300.0, 80.0)
            .key(1_u32)
            .animate(Spring::SWIFT)
    ]
    .into();
    let mut root = Node::new(one);
    let first_on = On {
        surface: &showing,
        parent: None,
        size: (300, 80),
        content: Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 80.0,
        },
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: false,
        snap_glass_ink: false,
    };
    let _ = drawn.draw(
        first_on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &style,
    );

    let two: crate::View<()> = column![
        empty()
            .min_size(300.0, 80.0)
            .key(2_u32)
            .animate(Spring::SWIFT),
        empty()
            .min_size(300.0, 80.0)
            .key(1_u32)
            .animate(Spring::SWIFT),
    ]
    .into();
    root.update(two, &mut gone);
    showing.edits.borrow_mut().clear();
    let grown_on = On {
        size: (300, 160),
        content: Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 160.0,
        },
        ..first_on
    };
    let _ = drawn.draw(
        grown_on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &style,
    );
    let edits = std::mem::take(&mut *showing.edits.borrow_mut());
    assert!(
        edits.iter().any(
            |edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Translation)
        ),
        "content-sized growth must let animated siblings glide to their new position: {edits:?}"
    );

    drop(drawn);
    drop(showing);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn style_tone_change_snaps_recolor_fills_borders_and_text_atomically() {
    use meridian_canvas::{Channel, Edit, NodeData};
    use meridian_motion::Spring;
    use meridian_style::{Choices, Scheme, Style};
    use meridian_text::Typesetter;

    use crate::{
        Widget, WidgetLayout, WidgetLook, WidgetMotion,
        app::{Drawn, On},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        tree::{Node, Place},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let untinted = Style::new(Choices {
        scheme: Scheme::Dark,
        surface_tint: 0.0,
        ..Choices::default()
    });
    let tinted = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0x3584e4,
        surface_tint: 1.0,
        ..Choices::default()
    });
    let make = |style: &Style| -> crate::View<()> {
        crate::overlay![crate::label("Surface").foreground(style.card.foreground)]
            .min_size(180.0, 44.0)
            .background(style.card.background)
            .border(1.0, style.card.rim)
            .color_transition(Spring::QUICK)
            .key("card")
            .into()
    };

    let mut typesetter = Typesetter::default();
    let showing = RecordingShowing::new(&display);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let mut root = Node::new(make(&untinted).styled_in(&untinted));
    let on = On {
        surface: &showing,
        parent: None,
        size: (240, 80),
        content: Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 80.0,
        },
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: false,
        snap_glass_ink: false,
    };
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &untinted,
    );

    root.update(make(&tinted).styled_in(&tinted), &mut gone);
    showing.edits.borrow_mut().clear();
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &tinted,
    );
    let edits = std::mem::take(&mut *showing.edits.borrow_mut());
    assert!(
        !edits
            .iter()
            .any(|edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Color)),
        "style tone change must commit colors atomically without gliding Channel::Color: {edits:?}"
    );
    let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Node {
                node: NodeData::Rectangle(rect),
                ..
            } if close(rect.color, tinted.card.background)
                && rect.border.is_some_and(|b| close(b.color, tinted.card.rim))
        )),
        "style tone change must emit new fill and border together in one Edit::Node: {edits:?}"
    );

    drop(drawn);
    drop(showing);
    drop(display);
    server.join().expect("server thread");
}

fn glass_card_view() -> crate::View<()> {
    use crate::{Widget, WidgetLayout, surface::WidgetMaterial};
    crate::overlay![crate::label("Status")]
        .min_size(180.0, 44.0)
        .adaptive_bar()
        .key("card")
        .into()
}

fn glass_recolor_count(edits: &[meridian_canvas::Edit]) -> usize {
    let expected = crate::app::drawn::measure::GLASS_RECOLOR.response as f32;
    edits
        .iter()
        .filter(|edit| {
            matches!(
                edit,
                meridian_canvas::Edit::Animate(anim)
                    if anim.channel == meridian_canvas::Channel::Color
                        && matches!(
                            anim.curve,
                            meridian_canvas::Curve::Spring { response }
                                if (response - expected).abs() < 1e-4
                        )
            )
        })
        .count()
}

fn slow_glass_card_view() -> crate::View<()> {
    use crate::{Widget, WidgetLayout, WidgetLook, WidgetMotion, paint, surface::WidgetMaterial};
    let slow_child = crate::overlay![crate::label("Live")]
        .min_size(120.0, 32.0)
        .background(paint::ACCENT_TEXT)
        .color_transition(meridian_motion::Spring::SLOW)
        .key("slow-child");
    crate::overlay![slow_child]
        .min_size(180.0, 44.0)
        .adaptive_bar()
        .key("card")
        .into()
}

fn polarity_on(surface: &RecordingShowing) -> crate::app::On<'_> {
    crate::app::On {
        surface,
        parent: None,
        size: (240, 80),
        content: crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 80.0,
        },
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: false,
        snap_glass_ink: false,
    }
}

#[test]
fn glass_polarity_live_flip_glides_text_keeping_card_fill_steady_while_first_open_snaps() {
    use meridian_canvas::{Channel, Edit};
    use meridian_style::{Choices, Scheme, Style};
    use meridian_text::Typesetter;

    use crate::{
        app::{Drawn, On},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        tree::Node,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let dark_ink = dark.for_glass_polarity(true);

    let mut typesetter = Typesetter::default();
    let showing = RecordingShowing::new(&display);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let mut root = Node::new(glass_card_view().styled_in(&dark));
    let base_on = polarity_on(&showing);
    let mut redraw = |on: On<'_>, style: &Style| {
        root.update(glass_card_view().styled_in(style), &mut gone);
        showing.edits.borrow_mut().clear();
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            style,
        );
        std::mem::take(&mut *showing.edits.borrow_mut())
    };
    let _ = redraw(base_on, &dark);

    let live_edits = redraw(base_on, &dark_ink);
    assert_eq!(
        glass_recolor_count(&live_edits),
        1,
        "live flip must glide label text via GLASS_RECOLOR while keeping neutral card fill steady: {live_edits:?}"
    );

    let snap_edits = redraw(
        On {
            snap_glass_ink: true,
            ..base_on
        },
        &dark,
    );
    assert!(
        !snap_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if Channel::RECOLOR.contains(&anim.channel)
        )),
        "first-open snap must not emit any recolor animations: {snap_edits:?}"
    );

    drop((drawn, showing, display));
    server.join().expect("server thread");
}

#[test]
fn glass_polarity_live_flip_overrides_widget_color_transition_with_quick_spring() {
    use meridian_canvas::{Channel, Curve, Edit};
    use meridian_style::{Choices, Scheme, Style};
    use meridian_text::Typesetter;

    use crate::{
        app::Drawn, display::Display, focus::touch_tests::spawn_loupe_stub_server, tree::Node,
    };

    assert_eq!(
        crate::app::drawn::measure::GLASS_RECOLOR,
        meridian_motion::Spring::QUICK
    );
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let dark_ink = dark.for_glass_polarity(true);

    let mut typesetter = Typesetter::default();
    let showing = RecordingShowing::new(&display);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let mut root = Node::new(slow_glass_card_view().styled_in(&dark));
    let on = polarity_on(&showing);
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &dark,
    );

    root.update(slow_glass_card_view().styled_in(&dark_ink), &mut gone);
    showing.edits.borrow_mut().clear();
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &dark_ink,
    );
    let live_edits = std::mem::take(&mut *showing.edits.borrow_mut());

    let expected = crate::app::drawn::measure::GLASS_RECOLOR.response as f32;
    let color_anims: Vec<f32> = live_edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Animate(anim) if anim.channel == Channel::Color => match anim.curve {
                Curve::Spring { response } => Some(response),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        color_anims.len(),
        2,
        "expected child background and child text to animate via GLASS_RECOLOR while neutral card fill stays steady: {live_edits:?}"
    );
    assert!(
        color_anims
            .iter()
            .all(|&response| (response - expected).abs() < 1e-4),
        "live polarity flip must use GLASS_RECOLOR ({expected}) everywhere, overriding child Spring::SLOW: {color_anims:?}"
    );

    drop((drawn, showing, display));
    server.join().expect("server thread");
}

fn build_recolor_scene(style: &meridian_style::Style) -> crate::View<()> {
    use crate::{Widget, WidgetLayout, WidgetLook, surface::WidgetMaterial};

    let rimmed = crate::empty()
        .min_size(60.0, 24.0)
        .background(crate::paint::GLASS_CONTROL)
        .inset()
        .key("rimmed");
    let gradient = crate::empty()
        .min_size(60.0, 24.0)
        .background(crate::Fill::Gradient {
            top: style.glass_accent().color,
            bottom: style.glass_destructive().color,
        })
        .key("gradient");
    let vector = crate::path(
        [
            crate::Segment::Move(0.0, 0.0),
            crate::Segment::Line(1.0, 1.0),
        ],
        crate::Trace::Line(2.0, crate::Paint::Foreground(1.0)),
    )
    .min_size(16.0, 16.0)
    .key("path");
    let symbol = crate::icon("dialog-information-symbolic", 16.0).key("icon");
    crate::View::from(
        crate::overlay![crate::column![rimmed, gradient, vector, symbol]]
            .min_size(200.0, 80.0)
            .adaptive_bar()
            .key("card"),
    )
    .styled_in(style)
}

#[test]
fn glass_polarity_live_flip_glides_all_recolor_channels_and_snaps_on_first_open() {
    use meridian_canvas::{Channel, Curve, Edit};
    use meridian_style::{Choices, Scheme, Style};
    use meridian_text::Typesetter;

    use crate::{
        app::{Drawn, On},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        tree::Node,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let dark = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let light = dark.for_glass_polarity(true);

    let mut typesetter = Typesetter::default();
    let showing = RecordingShowing::new(&display);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let mut root = Node::new(build_recolor_scene(&dark));
    let on = polarity_on(&showing);
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &dark,
    );

    root.update(build_recolor_scene(&light), &mut gone);
    showing.edits.borrow_mut().clear();
    let _ = drawn.draw(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &light,
    );
    let live_edits = std::mem::take(&mut *showing.edits.borrow_mut());

    let expected = crate::app::drawn::measure::GLASS_RECOLOR.response as f32;
    let mut seen_channels = Vec::new();
    for edit in &live_edits {
        if let Edit::Animate(anim) = edit
            && Channel::RECOLOR.contains(&anim.channel)
        {
            match anim.curve {
                Curve::Spring { response } => assert!(
                    (response - expected).abs() < 1e-4,
                    "recolor channel {:?} used wrong spring {response} (expected {expected})",
                    anim.channel
                ),
                other => panic!(
                    "recolor channel {:?} used non-spring curve {other:?}",
                    anim.channel
                ),
            }
            seen_channels.push(anim.channel);
        }
    }
    for required in Channel::RECOLOR {
        assert!(
            seen_channels.contains(&required),
            "expected GLASS_RECOLOR animation on {required:?}; saw {seen_channels:?}"
        );
    }

    root.update(build_recolor_scene(&dark), &mut gone);
    showing.edits.borrow_mut().clear();
    let _ = drawn.draw(
        On {
            snap_glass_ink: true,
            ..on
        },
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &dark,
    );
    let snap_edits = std::mem::take(&mut *showing.edits.borrow_mut());
    assert!(
        !snap_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if Channel::RECOLOR.contains(&anim.channel)
        )),
        "snap_glass_ink must snap all recolor channels cleanly: {snap_edits:?}"
    );

    drop((drawn, showing, display));
    server.join().expect("server thread");
}
