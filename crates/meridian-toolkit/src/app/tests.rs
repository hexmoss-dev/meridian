use super::*;

#[test]
fn drag_hotspot_offsets_above_finger_for_touch_and_keeps_explicit() {
    assert_eq!(drag_hotspot((80, 40), None, false), (40, 20));
    assert_eq!(
        drag_hotspot((80, 40), None, true),
        (40, (40.0 + TOUCH_DRAG_CLEARANCE) as i32)
    );
    assert_eq!(
        drag_hotspot(
            (80, 40),
            Some(meridian_canvas::Point { x: 10.0, y: 12.0 }),
            true
        ),
        (10, 12)
    );
}

#[test]
fn hotspot_offset_delta_preserves_screen_anchor_across_shrink() {
    use crate::surface::hotspot_offset_delta;

    let first = hotspot_offset_delta((0, 0), (260, 210));
    assert_eq!(first, (-260, -210));
    let shrink = hotspot_offset_delta((260, 210), (64, 64));
    assert_eq!(shrink, (196, 146));
    assert_eq!((first.0 + shrink.0, first.1 + shrink.1), (-64, -64));
}

fn write_wl_string(buf: &mut Vec<u8>, text: &str) {
    let len = text.len() + 1;
    let padded = (len + 3) & !3;
    buf.extend_from_slice(&u32::try_from(len).expect("str len").to_ne_bytes());
    buf.extend_from_slice(text.as_bytes());
    buf.resize(buf.len() + (padded - text.len()), 0);
}

fn write_wl_global(
    stream: &mut std::os::unix::net::UnixStream,
    registry: u32,
    name: u32,
    interface: &str,
    version: u32,
) {
    use std::io::Write;
    let mut payload = Vec::new();
    payload.extend_from_slice(&name.to_ne_bytes());
    write_wl_string(&mut payload, interface);
    payload.extend_from_slice(&version.to_ne_bytes());
    let size = u32::try_from(8 + payload.len()).expect("msg size");
    let mut msg = Vec::with_capacity(size as usize);
    msg.extend_from_slice(&registry.to_ne_bytes());
    msg.extend_from_slice(&(size << 16).to_ne_bytes());
    msg.extend_from_slice(&payload);
    let _ = stream.write_all(&msg);
}

type RecordedOffsets = std::sync::Arc<std::sync::Mutex<Vec<(u32, i32, i32)>>>;

fn spawn_offset_stub_server() -> (
    std::os::unix::net::UnixStream,
    RecordedOffsets,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};
    let offsets: RecordedOffsets = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let offsets_server = std::sync::Arc::clone(&offsets);
    let (client, mut sock) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let handle = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut reg_id = None;
        while sock.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
            let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
            let size = (word >> 16) as usize;
            let opcode = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if sock.read_exact(&mut payload).is_err() {
                break;
            }
            if object == 1 && opcode == 1 && payload.len() >= 4 {
                let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                reg_id = Some(reg);
                for (id, iface, ver) in [
                    (1, "wl_compositor", 5),
                    (2, "xdg_wm_base", 3),
                    (3, "meridian_canvas_manager_v1", 1),
                    (4, "wl_seat", 5),
                    (5, "wl_data_device_manager", 3),
                ] {
                    write_wl_global(&mut sock, reg, id, iface, ver);
                }
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let mut reply = Vec::with_capacity(24);
                reply.extend_from_slice(&cb.to_ne_bytes());
                reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                reply.extend_from_slice(&0_u32.to_ne_bytes());
                reply.extend_from_slice(&1_u32.to_ne_bytes());
                reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                reply.extend_from_slice(&cb.to_ne_bytes());
                let _ = sock.write_all(&reply);
            } else if Some(object) != reg_id && opcode == 10 && payload.len() == 8 {
                let dx = i32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let dy = i32::from_ne_bytes([payload[4], payload[5], payload[6], payload[7]]);
                offsets_server
                    .lock()
                    .expect("offsets")
                    .push((object, dx, dy));
            }
        }
    });
    (client, offsets, handle)
}

fn shrinking_drag_lift() -> Lift<()> {
    use crate::{
        Widget, WidgetInput, WidgetLayout, WidgetMotion,
        view::{Align, DropData, Insets, empty},
    };
    let icon: MakesIcon<()> = Rc::new(|preview: &DragPreview| {
        let (side_w, side_h, origin_x, origin_y, hx, hy) = if preview.settled {
            (100.0, 100.0, 20.0, 20.0, 50.0, 50.0)
        } else {
            (300.0, 240.0, 150.0, 110.0, 180.0, 140.0)
        };
        let card = empty()
            .min_size(60.0, 60.0)
            .margin(Insets {
                top: origin_y,
                left: origin_x,
                ..Insets::default()
            })
            .align(Align::Start, Align::Start)
            .animate(meridian_motion::Spring::SWIFT)
            .enter_from(-90.0, -60.0, 1)
            .key(1);
        crate::overlay![card]
            .min_size(side_w, side_h)
            .max_width(side_w)
            .max_height(side_h)
            .drag_hotspot(hx, hy)
            .into()
    });
    Lift {
        by: crate::view::Finger::Pointer,
        carried: DropData::Files(vec!["file:///tmp/a".into(), "file:///tmp/b".into()]),
        thrown_away: false,
        icon,
        lifting: DragPreview {
            taken: false,
            action: None,
            settled: false,
            from: (30.0, 30.0),
            size: (60.0, 60.0),
            cell: Some(0),
            fellows: Vec::new(),
            by_touch: false,
        },
        ended: None,
        refused: None,
        detach: None,
        turned_down: Rc::new(Cell::new(false)),
    }
}

#[test]
fn carrying_shrinks_icon_surface_and_shifts_offset_after_arrival_settles() {
    use crate::surface::Shared as SurfaceShared;

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, offsets, server) = spawn_offset_stub_server();
    let display = Display::from_socket(client).expect("display");
    let shared = display.shared();
    let origin = shared
        .globals
        .compositor
        .create_surface(&shared.handle, SurfaceShared::default());
    {
        let mut heard = shared.heard.borrow_mut();
        let seat = heard.seats[0].clone();
        heard.pressed = Some((seat, 1));
    }

    let mut typesetter = Typesetter::default();
    let style = Style::new(meridian_style::Choices::default());
    let mut carrying = Carrying::lift(
        &display,
        shrinking_drag_lift(),
        &origin,
        &mut typesetter,
        false,
    )
    .expect("carrying lift");
    assert_eq!(carrying.size, (300, 240));
    assert_eq!(carrying.hotspot, (180, 140));
    assert!(!carrying.lifting.settled);

    carrying.draw(&display, &mut typesetter, &style);
    display.roundtrip();
    assert!(carrying.drawn.has_pending_arrivals());

    let icon_id = wayland_client::Proxy::id(carrying.surface.wl_surface()).protocol_id();
    let offsets_for_icon = || -> Vec<(i32, i32)> {
        offsets
            .lock()
            .expect("offsets")
            .iter()
            .filter(|&&(id, _, _)| id == icon_id)
            .map(|&(_, x, y)| (x, y))
            .collect()
    };
    assert_eq!(offsets_for_icon(), [(-180, -140)]);

    let pending = carrying.drawn.pending_arrival_cookies();
    carrying.surface.push_settled_for_test(&pending);
    carrying.follow(&mut typesetter);
    assert!(carrying.lifting.settled);
    assert_eq!(carrying.size, (100, 100));
    assert_eq!(carrying.hotspot, (50, 50));
    assert!(carrying.snap_next_draw);

    carrying.draw(&display, &mut typesetter, &style);
    display.roundtrip();
    let all_offsets = offsets_for_icon();
    assert_eq!(all_offsets, [(-180, -140), (130, 90)]);
    let cumulative = all_offsets
        .iter()
        .fold((0, 0), |(ax, ay), &(dx, dy)| (ax + dx, ay + dy));
    assert_eq!(cumulative, (-50, -50));

    let reduced = Carrying::lift(
        &display,
        shrinking_drag_lift(),
        &origin,
        &mut typesetter,
        true,
    )
    .expect("reduced motion lift");
    assert!(reduced.lifting.settled);
    assert_eq!(reduced.size, (100, 100));
    assert_eq!(reduced.hotspot, (50, 50));

    drop(carrying);
    drop(reduced);
    drop(origin);
    drop(display);
    server.join().expect("server thread");
}

fn test_drag_lift(icon: MakesIcon<()>) -> Lift<()> {
    Lift {
        by: crate::view::Finger::Pointer,
        carried: crate::view::DropData::Files(vec!["file:///tmp/a".into()]),
        thrown_away: false,
        icon,
        lifting: DragPreview {
            taken: false,
            action: None,
            settled: false,
            from: (30.0, 30.0),
            size: (60.0, 60.0),
            cell: Some(0),
            fellows: Vec::new(),
            by_touch: false,
        },
        ended: None,
        refused: None,
        detach: None,
        turned_down: Rc::new(Cell::new(false)),
    }
}

fn shrinking_drag_preview(preview: &DragPreview, content: crate::View<()>) -> crate::View<()> {
    use crate::{WidgetInput, WidgetLayout};

    let (side_w, side_h, hx, hy) = if preview.settled {
        (100.0, 100.0, 50.0, 50.0)
    } else {
        (300.0, 240.0, 180.0, 140.0)
    };
    crate::overlay![content]
        .min_size(side_w, side_h)
        .max_width(side_w)
        .max_height(side_h)
        .drag_hotspot(hx, hy)
        .into()
}

fn opacity_replace_drag_icon(phase: Rc<Cell<u8>>) -> MakesIcon<()> {
    use crate::{
        Widget, WidgetLayout, WidgetLook, WidgetMotion,
        view::{Align, Insets, empty},
    };

    Rc::new(move |preview: &DragPreview| {
        let (origin_x, origin_y) = if preview.settled {
            (20.0, 20.0)
        } else {
            (150.0, 110.0)
        };
        let opacity = if phase.get() == 1 { 0.6 } else { 1.0 };
        let content = empty()
            .min_size(60.0, 60.0)
            .margin(Insets {
                top: origin_y,
                left: origin_x,
                ..Insets::default()
            })
            .align(Align::Start, Align::Start)
            .opacity(opacity)
            .animate(meridian_motion::Spring::SWIFT)
            .enter_from(-90.0, -60.0, 1)
            .enter_opacity(0.0, 1)
            .key(1);
        shrinking_drag_preview(preview, content)
    })
}

fn unmount_drag_icon(unmounted: Rc<Cell<bool>>) -> MakesIcon<()> {
    use crate::{
        Widget, WidgetLayout, WidgetMotion,
        view::{Align, empty},
    };

    Rc::new(move |preview: &DragPreview| {
        let content = if unmounted.get() {
            empty().min_size(60.0, 60.0).key(2)
        } else {
            empty()
                .min_size(60.0, 60.0)
                .align(Align::Start, Align::Start)
                .enter_from(-90.0, -60.0, 1)
                .key(1)
        };
        shrinking_drag_preview(preview, content)
    })
}

#[test]
fn carrying_shrinks_when_mid_arrival_rebuild_replaces_or_unmounts_arriving_node() {
    use crate::surface::Shared as SurfaceShared;

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _offsets, server) = spawn_offset_stub_server();
    let display = Display::from_socket(client).expect("display");
    let shared = display.shared();
    let origin = shared
        .globals
        .compositor
        .create_surface(&shared.handle, SurfaceShared::default());
    {
        let mut heard = shared.heard.borrow_mut();
        let seat = heard.seats[0].clone();
        heard.pressed = Some((seat, 1));
    }

    let phase = Rc::new(Cell::new(0u8));
    let mut typesetter = Typesetter::default();
    let style = Style::new(meridian_style::Choices::default());
    let mut carrying = Carrying::lift(
        &display,
        test_drag_lift(opacity_replace_drag_icon(Rc::clone(&phase))),
        &origin,
        &mut typesetter,
        false,
    )
    .expect("carrying lift");
    carrying.draw(&display, &mut typesetter, &style);
    assert_eq!(carrying.drawn.pending_arrival_cookies().len(), 2);

    phase.set(1);
    carrying
        .root
        .update((carrying.icon)(&carrying.lifting), &mut carrying.gone);
    carrying.draw(&display, &mut typesetter, &style);
    assert!(!carrying.lifting.settled);
    let remaining = carrying.drawn.pending_arrival_cookies();
    assert_eq!(remaining.len(), 1);

    carrying.surface.push_settled_for_test(&remaining);
    carrying.follow(&mut typesetter);
    assert!(carrying.lifting.settled);
    assert_eq!(carrying.size, (100, 100));
    assert_eq!(carrying.hotspot, (50, 50));

    let unmounted = Rc::new(Cell::new(false));
    let mut unmounting = Carrying::lift(
        &display,
        test_drag_lift(unmount_drag_icon(Rc::clone(&unmounted))),
        &origin,
        &mut typesetter,
        false,
    )
    .expect("unmounting lift");
    unmounting.draw(&display, &mut typesetter, &style);
    assert_eq!(unmounting.drawn.pending_arrival_cookies().len(), 1);
    unmounted.set(true);
    unmounting
        .root
        .update((unmounting.icon)(&unmounting.lifting), &mut unmounting.gone);
    unmounting.draw(&display, &mut typesetter, &style);
    assert!(unmounting.lifting.settled);
    assert!(!unmounting.drawn.has_pending_arrivals());
    assert_eq!(unmounting.size, (100, 100));
    assert_eq!(unmounting.hotspot, (50, 50));

    drop(unmounting);
    drop(carrying);
    drop(origin);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn placement_applies_touch_clearance_for_point_menus() {
    let mut typesetter = Typesetter::default();
    let (pdx, pdy) = crate::menu::FROM_POINT;
    let (tdx, tdy) = crate::menu::FROM_POINT_TOUCH;
    let anchor = (100, 100, 1, 1);

    // Pointer context menus keep pointer clearance regardless of static density tier.
    crate::density::with_density(meridian_style::Density::Comfortable, || {
        let mut pointer_pop = crate::tree::Popover::<()>::context_menu(
            crate::view::empty(),
            (0.0, 0.0),
            false,
            None,
            false,
        );
        let pointer_place = describe::placement(
            &mut pointer_pop,
            anchor,
            (800, 600),
            &mut typesetter,
            false,
            true,
        );
        assert_eq!(
            pointer_place.anchor,
            (
                100 - pdx as i32,
                100 - pdy as i32,
                1 + 2 * pdx as i32,
                1 + 2 * pdy as i32,
            )
        );
    });

    let mut touch_pop = crate::tree::Popover::<()>::context_menu(
        crate::view::empty(),
        (0.0, 0.0),
        false,
        Some(crate::view::Finger::Touch(0)),
        false,
    );
    let touch_place = describe::placement(
        &mut touch_pop,
        anchor,
        (800, 600),
        &mut typesetter,
        true,
        true,
    );
    assert_eq!(
        touch_place.anchor,
        (
            100 - tdx as i32,
            100 - tdy as i32,
            1 + 2 * tdx as i32,
            1 + 2 * tdy as i32,
        )
    );
}

#[test]
fn pointer_menu_flips_inward_near_parent_edges() {
    use crate::{
        WidgetLayout,
        view::{Align, Side, empty},
    };

    let mut typesetter = Typesetter::default();
    let make_menu = || {
        let mut pop = crate::tree::Popover::<()>::context_menu(
            empty().min_size(180.0, 140.0),
            (0.0, 0.0),
            false,
            None,
            false,
        );
        pop.options.pointer = true;
        pop
    };

    // Plenty of room right and below: stays Start / Bottom.
    let center = describe::placement(
        &mut make_menu(),
        (100, 100, 1, 1),
        (800, 600),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!((center.align, center.side), (Align::Start, Side::Bottom));

    // Near right edge of parent window: flips horizontally to Align::End.
    let near_right = describe::placement(
        &mut make_menu(),
        (740, 100, 1, 1),
        (800, 600),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!(
        (near_right.align, near_right.side),
        (Align::End, Side::Bottom)
    );

    // Near bottom-right corner: flips both inward.
    let near_bottom_right = describe::placement(
        &mut make_menu(),
        (740, 560, 1, 1),
        (800, 600),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!(
        (near_bottom_right.align, near_bottom_right.side),
        (Align::End, Side::Top)
    );

    // Narrow parent where neither side fits inside parent bounds: does not flip off left edge.
    let narrow = describe::placement(
        &mut make_menu(),
        (120, 80, 1, 1),
        (200, 160),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!((narrow.align, narrow.side), (Align::Start, Side::Bottom));

    // Explicit End / Top near top-left edge flips back to Start / Bottom.
    let mut reverse_menu = make_menu();
    reverse_menu.options.align = Align::End;
    reverse_menu.side = Side::Top;
    let near_top_left = describe::placement(
        &mut reverse_menu,
        (40, 40, 1, 1),
        (800, 600),
        &mut typesetter,
        false,
        true,
    );
    assert_eq!(
        (near_top_left.align, near_top_left.side),
        (Align::Start, Side::Bottom)
    );
}
