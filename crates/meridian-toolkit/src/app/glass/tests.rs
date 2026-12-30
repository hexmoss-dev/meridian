use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use meridian_canvas::{Edit, NodeData};
use meridian_style::{BackdropPolarity, Choices, Scheme, Style, Tier};
use meridian_text::Typesetter;
use wayland_client::protocol::wl_surface::WlSurface;

use super::{
    GaugeRect, GlassProbe, PROBE_TIMEOUT, active_glass_bounds, gauge_rect_drifted, probe_step,
};
use crate::{
    Align, View, WidgetLayout, WidgetLook,
    app::{Drawn, On},
    display::Display,
    empty,
    focus::touch_tests::spawn_loupe_stub_server,
    overlay,
    surface::{Showing, Told, WidgetMaterial},
    tree::{Node, Place},
};

fn layout(view: View<()>, style: &Style, size: (u32, u32)) -> Node<()> {
    let mut view = view;
    view.in_style(style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: size.0 as f32,
            height: size.1 as f32,
        },
        &mut typesetter,
    );
    root
}

#[test]
fn active_glass_bounds_measures_only_visible_shell_glass_panes() {
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    // Full-screen transparent overlay holding a centered 300x200 adaptive bar pane.
    let card = empty()
        .min_size(300.0, 200.0)
        .adaptive_bar()
        .align(Align::Center, Align::Center);
    let full: View<()> = overlay![card].into();
    let root = layout(full, &style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((350.0, 300.0, 300.0, 200.0))
    );

    // Theme-toned frosted Card and Menu panes never trigger backdrop probing.
    for tier in [Tier::Card, Tier::Menu] {
        let frosted = empty()
            .min_size(300.0, 200.0)
            .part(tier)
            .align(Align::Center, Align::Center);
        let root = layout(overlay![frosted].into(), &style, (1000, 800));
        assert_eq!(active_glass_bounds(&root, (1000, 800)), None);
    }

    // Hidden (zero-opacity) glass bar produces no gauge rect.
    let invisible = empty()
        .min_size(300.0, 200.0)
        .adaptive_bar()
        .opacity(0.0)
        .align(Align::Center, Align::Center);
    let root = layout(overlay![invisible].into(), &style, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);

    // Plain opaque surface (glass off) produces no gauge rect.
    let opaque = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    });
    let card = empty()
        .min_size(300.0, 200.0)
        .adaptive_bar()
        .align(Align::Center, Align::Center);
    let root = layout(overlay![card].into(), &opaque, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);
}

#[test]
fn gauge_rect_drifted_transitions_immediately_and_filters_subpixel_jitter() {
    assert!(!gauge_rect_drifted(None, None));
    assert!(gauge_rect_drifted(None, Some((10.0, 20.0, 100.0, 40.0))));
    assert!(gauge_rect_drifted(Some((10.0, 20.0, 100.0, 40.0)), None));
    assert!(!gauge_rect_drifted(
        Some((10.0, 20.0, 100.0, 40.0)),
        Some((11.0, 20.0, 100.0, 41.0))
    ));
    assert!(gauge_rect_drifted(
        Some((10.0, 20.0, 100.0, 40.0)),
        Some((12.0, 20.0, 100.0, 40.0))
    ));
}

#[test]
fn active_glass_bounds_gauges_only_adaptive_floating_panes() {
    use meridian_canvas::Contrast;

    use crate::view::Glass;

    let app_style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let sidebar = empty()
        .min_size(240.0, 800.0)
        .glass(Glass::for_sidebar(&app_style))
        .align(Align::Start, Align::Fill);
    let header = empty()
        .min_size(1000.0, 56.0)
        .glass(Glass::frosted(3, Contrast::None).at_edge([true; 4]))
        .align(Align::Fill, Align::Start);
    let toned = empty()
        .min_size(120.0, 40.0)
        .glass(Glass::frosted(3, Contrast::Dark))
        .align(Align::End, Align::End);
    let lens = empty()
        .min_size(32.0, 24.0)
        .glass(Glass::for_lens(&app_style))
        .align(Align::Start, Align::End);
    let frosted_card = empty()
        .min_size(140.0, 36.0)
        .glass(Glass::for_tier(&app_style, Tier::Card))
        .align(Align::Center, Align::Start);
    let scheme_bar_pill = empty()
        .min_size(180.0, 44.0)
        .glass(Glass::for_tier(&app_style, Tier::Bar))
        .align(Align::Center, Align::End);
    let floating_pill = empty()
        .min_size(180.0, 44.0)
        .glass(Glass::for_adaptive_bar(&app_style))
        .align(Align::Center, Align::Center);

    // Non-adaptive panes alone (sidebar, frosted header/card, toned, clear lens,
    // scheme-anchored app Tier::Bar pill) produce no gauge rect.
    let non_adaptive: View<()> =
        overlay![sidebar, header, toned, lens, frosted_card, scheme_bar_pill].into();
    let root = layout(non_adaptive, &app_style, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);

    // Adding an adaptive bar floating pill gauges strictly that pill's rect.
    let mixed: View<()> = overlay![
        empty()
            .min_size(240.0, 800.0)
            .glass(Glass::for_sidebar(&app_style))
            .align(Align::Start, Align::Fill),
        empty()
            .min_size(1000.0, 56.0)
            .glass(Glass::frosted(3, Contrast::None).at_edge([true; 4]))
            .align(Align::Fill, Align::Start),
        floating_pill,
    ]
    .into();
    let root = layout(mixed, &app_style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((410.0, 378.0, 180.0, 44.0))
    );
}

struct ProbeShowing {
    surface: WlSurface,
    gauge_capable: bool,
    commits: RefCell<Vec<(Option<GaugeRect>, Vec<Edit>)>>,
    staged_gauge: RefCell<Option<GaugeRect>>,
}

impl ProbeShowing {
    fn new(display: &Display, gauge_capable: bool) -> Self {
        let shared = display.shared();
        let surface = shared
            .globals
            .compositor
            .create_surface(&shared.handle, Arc::new(Mutex::new(Told::default())));
        Self {
            surface,
            gauge_capable,
            commits: RefCell::new(Vec::new()),
            staged_gauge: RefCell::new(None),
        }
    }
}

impl Showing for ProbeShowing {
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
    fn take_input(&self) -> Vec<(crate::seat::Input, Instant)> {
        Vec::new()
    }
    fn put_back(&self, _: Vec<(crate::seat::Input, Instant)>) {}
    fn edit(&self, edits: &[Edit]) {
        let gauge = self.staged_gauge.borrow_mut().take();
        self.commits.borrow_mut().push((gauge, edits.to_vec()));
    }
    fn take_frame(&self) -> bool {
        true
    }
    fn await_frame(&self) {}
    fn wl_surface(&self) -> &WlSurface {
        &self.surface
    }
    fn want_cursor(&self, _: Option<crate::view::Cursor>) {}
    fn supports_gauge(&self) -> bool {
        self.gauge_capable
    }
    fn stage_gauge_rect(&self, rect: Option<GaugeRect>) {
        *self.staged_gauge.borrow_mut() = rect;
    }
}

fn assert_probe_commit(
    commits: &[(Option<GaugeRect>, Vec<Edit>)],
    expected_gauge: GaugeRect,
) -> meridian_canvas::NodeId {
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].0, Some(expected_gauge));
    match commits[0].1.as_slice() {
        [
            Edit::Size {
                width: 1000,
                height: 800,
            },
            Edit::Node {
                id,
                node: NodeData::Group(group),
            },
            Edit::Root(Some(root_id)),
        ] if id == root_id && (group.opacity - 1.0).abs() < f32::EPSILON => *id,
        other => panic!("unexpected probe commit edits: {other:?}"),
    }
}

fn assert_real_draw_replaces_probe(
    commits: &[(Option<GaugeRect>, Vec<Edit>)],
    probe_node: meridian_canvas::NodeId,
) {
    assert_eq!(commits.len(), 2);
    let real_edits = &commits[1].1;
    let root_pos = real_edits
        .iter()
        .position(|edit| matches!(edit, Edit::Root(Some(id)) if *id != probe_node))
        .expect("real draw must install non-probe root");
    let destroy_pos = real_edits
        .iter()
        .position(|edit| *edit == Edit::Destroy(probe_node))
        .expect("real draw must destroy temporary probe node");
    assert!(
        root_pos < destroy_pos,
        "new root must be installed before destroying probe_node"
    );
}

#[test]
fn probe_step_commits_empty_group_with_staged_gauge_and_destroys_on_real_draw() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, _server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let surface = ProbeShowing::new(&display, true);
    let light_style = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    });
    let card = empty()
        .min_size(300.0, 200.0)
        .adaptive_bar()
        .align(Align::Center, Align::Center);
    let mut root = layout(overlay![card].into(), &light_style, (1000, 800));
    let mut drawn = Drawn::default();
    let mut probe = GlassProbe::Idle;
    let mut polarity = BackdropPolarity::new();
    let mut gauged = None;
    let t0 = Instant::now();

    assert!(probe_step(
        &mut probe,
        polarity,
        &mut gauged,
        &mut drawn,
        &surface,
        &root,
        (1000, 800),
        true,
        t0,
    ));
    assert!(probe.is_pending());
    assert!(drawn.root.is_none());
    let expected_gauge = (350.0, 300.0, 300.0, 200.0);
    assert_eq!(gauged, Some(expected_gauge));
    let probe_node = assert_probe_commit(&surface.commits.borrow(), expected_gauge);

    assert!(probe_step(
        &mut probe,
        polarity,
        &mut gauged,
        &mut drawn,
        &surface,
        &root,
        (1000, 800),
        true,
        t0 + Duration::from_millis(8),
    ));
    assert_eq!(surface.commits.borrow().len(), 1);

    let change = polarity.update_at(&light_style, 20, t0 + Duration::from_millis(16));
    assert!(change.changed() && change.snaps());
    assert!(probe.resolve_if_pending());
    assert!(!probe_step(
        &mut probe,
        polarity,
        &mut gauged,
        &mut drawn,
        &surface,
        &root,
        (1000, 800),
        true,
        t0 + Duration::from_millis(16),
    ));
    assert_eq!(probe, GlassProbe::Done);
    assert_eq!(drawn.pending_probe_destroy, Some(probe_node));

    let adapted = polarity.style_for(&light_style);
    let mut typesetter = Typesetter::default();
    let mut gone = Vec::new();
    let on = On {
        surface: &surface,
        parent: None,
        size: (1000, 800),
        content: Place {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 800.0,
        },
        solid: None,
        shows: true,
        track_arrivals: false,
        snap_layout: false,
        snap_on_resize: false,
        snap_glass_ink: true,
    };
    let _ = drawn.draw_in(
        on,
        &mut root,
        &mut gone,
        None,
        &display,
        &mut typesetter,
        &adapted,
        &light_style,
    );
    assert!(drawn.root.is_some());
    assert!(drawn.pending_probe_destroy.is_none());
    assert_real_draw_replaces_probe(&surface.commits.borrow(), probe_node);
}

#[test]
fn probe_step_releases_on_matching_polarity_timeout_and_bypass_cases() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, _server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let surface = ProbeShowing::new(&display, true);
    let dark_style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let card = empty()
        .min_size(240.0, 120.0)
        .adaptive_bar()
        .align(Align::Center, Align::Center);
    let root = layout(overlay![card].into(), &dark_style, (800, 600));
    let t0 = Instant::now();

    // Timeout fallback releases a pending probe when no behind reading arrives.
    let mut drawn = Drawn::default();
    let mut probe = GlassProbe::Idle;
    let polarity = BackdropPolarity::new();
    let mut gauged = None;
    assert!(probe_step(
        &mut probe,
        polarity,
        &mut gauged,
        &mut drawn,
        &surface,
        &root,
        (800, 600),
        true,
        t0,
    ));
    assert!(!probe_step(
        &mut probe,
        polarity,
        &mut gauged,
        &mut drawn,
        &surface,
        &root,
        (800, 600),
        true,
        t0 + PROBE_TIMEOUT,
    ));
    assert_eq!(probe, GlassProbe::Done);
    assert!(drawn.pending_probe_destroy.is_some());

    // Inactive reset restores Idle so uncover probes freshly again.
    probe.reset_for_inactive();
    assert_eq!(probe, GlassProbe::Idle);

    // Matching polarity (PolarityChange::Unchanged) still resolves the probe via measured().
    let mut matching_polarity = BackdropPolarity::new();
    let mut drawn2 = Drawn::default();
    let mut gauged2 = None;
    assert!(probe_step(
        &mut probe,
        matching_polarity,
        &mut gauged2,
        &mut drawn2,
        &surface,
        &root,
        (800, 600),
        true,
        t0,
    ));
    let change = matching_polarity.update_at(&dark_style, 20, t0 + Duration::from_millis(8));
    assert!(!change.changed());
    assert!(matching_polarity.measured().is_some());
    assert!(!probe_step(
        &mut probe,
        matching_polarity,
        &mut gauged2,
        &mut drawn2,
        &surface,
        &root,
        (800, 600),
        true,
        t0 + Duration::from_millis(8),
    ));
    assert_eq!(probe, GlassProbe::Done);

    // Non-eligible surfaces (e.g. own-drawing / covered) bypass probing without marking Done.
    let mut probe3 = GlassProbe::Idle;
    let mut drawn3 = Drawn::default();
    let mut gauged3 = None;
    let no_gauge = ProbeShowing::new(&display, false);
    assert!(!probe_step(
        &mut probe3,
        BackdropPolarity::new(),
        &mut gauged3,
        &mut drawn3,
        &no_gauge,
        &root,
        (800, 600),
        false,
        t0,
    ));
    assert_eq!(probe3, GlassProbe::Idle);
    assert!(no_gauge.commits.borrow().is_empty());
}

#[test]
fn draw_with_gauge_stages_resized_glass_bounds_in_single_commit() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let surface = ProbeShowing::new(&display, true);
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let card = empty()
        .min_size(200.0, 44.0)
        .glass(crate::view::Glass::frosted(
            2,
            meridian_canvas::Contrast::Adaptive,
        ))
        .align(Align::Center, Align::End);
    let mut view: View<()> = overlay![card].into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut drawn = Drawn::default();
    let mut gone = Vec::new();
    let mut typesetter = Typesetter::default();
    let mut gauged = None;
    let mut polarity = BackdropPolarity::new();
    let mut snap = false;

    for &(width, height) in &[(480_u32, 307_u32), (480_u32, 720_u32)] {
        let on = On {
            surface: &surface,
            parent: None,
            size: (width, height),
            content: Place {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
            snap_glass_ink: false,
        };
        let _ = drawn.draw_with_gauge(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            (&style, &style),
            Some(crate::app::drawn::GaugeSync {
                active: true,
                preserve_polarity: false,
                gauged: &mut gauged,
                polarity: &mut polarity,
                snap: &mut snap,
            }),
        );
    }

    let commits = surface.commits.borrow();
    assert_eq!(commits.len(), 2, "each resize draw must commit once");
    assert_eq!(commits[0].0, Some((140.0, 263.0, 200.0, 44.0)));
    assert_eq!(commits[1].0, Some((140.0, 676.0, 200.0, 44.0)));
    assert_eq!(gauged, Some((140.0, 676.0, 200.0, 44.0)));
    assert!(
        !gauge_rect_drifted(gauged, active_glass_bounds(&root, (480, 720))),
        "post-draw sync must see no remaining drift so no second gauge commit is sent"
    );

    drop(commits);
    drop(drawn);
    drop(root);
    drop(surface);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn active_glass_bounds_excludes_touched_only_and_disconnected_gaps() {
    use crate::{Insets, view::Glass};

    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });

    // Hover-only (`touched_only`) adaptive glass panes must not expand the
    // surface's backdrop gauge even while hovered.
    let bar = empty()
        .min_size(200.0, 40.0)
        .glass(Glass::for_adaptive_bar(&style))
        .align(Align::Center, Align::Start);
    let hover_pill = empty()
        .min_size(100.0, 40.0)
        .glass(Glass::for_adaptive_bar(&style))
        .align(Align::Start, Align::Start)
        .margin(Insets {
            top: 500.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        });
    let mut root = layout(overlay![bar, hover_pill].into(), &style, (1000, 800));
    root.children[1].look.touched_only = true;
    root.children[1].touched.hovered = true;
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((400.0, 0.0, 200.0, 40.0)),
        "touched_only hover glass must not pollute active_glass_bounds"
    );

    // Disconnected top and bottom bars must not union across the opaque
    // interior between them; the dominant cluster wins.
    let top_bar = empty()
        .min_size(300.0, 44.0)
        .glass(Glass::for_adaptive_bar(&style))
        .align(Align::Center, Align::Start)
        .margin(Insets {
            top: 12.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        });
    let bottom_bar = empty()
        .min_size(180.0, 44.0)
        .glass(Glass::for_adaptive_bar(&style))
        .align(Align::Center, Align::End)
        .margin(Insets {
            top: 0.0,
            right: 0.0,
            bottom: 12.0,
            left: 0.0,
        });
    let root = layout(overlay![top_bar, bottom_bar].into(), &style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((350.0, 12.0, 300.0, 44.0)),
        "disconnected top/bottom bars must gauge dominant cluster instead of spanning gap"
    );

    // Tightly adjacent pills with small gap still merge into one cluster.
    let left_pill = empty()
        .min_size(100.0, 40.0)
        .glass(Glass::for_adaptive_bar(&style))
        .align(Align::Start, Align::Start)
        .margin(Insets {
            top: 10.0,
            right: 0.0,
            bottom: 0.0,
            left: 100.0,
        });
    let right_pill = empty()
        .min_size(100.0, 40.0)
        .glass(Glass::for_adaptive_bar(&style))
        .align(Align::Start, Align::Start)
        .margin(Insets {
            top: 10.0,
            right: 0.0,
            bottom: 0.0,
            left: 208.0,
        });
    let root = layout(overlay![left_pill, right_pill].into(), &style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((100.0, 10.0, 208.0, 40.0)),
        "tightly adjacent glass pills should merge into one cluster"
    );
}

fn write_covered_events(
    server: &mut std::os::unix::net::UnixStream,
    canvases: &[u32],
    covered_cmd: Option<&std::sync::atomic::AtomicU8>,
) {
    use std::{io::Write, sync::atomic::Ordering};

    let Some(cmd) = covered_cmd else {
        return;
    };
    let next = cmd.swap(0, Ordering::AcqRel);
    if next != 1 && next != 2 {
        return;
    }
    let covered = u32::from(next == 1);
    for &canvas in canvases {
        let mut event = Vec::with_capacity(12);
        event.extend_from_slice(&canvas.to_ne_bytes());
        event.extend_from_slice(&((12_u32 << 16) | 2).to_ne_bytes());
        event.extend_from_slice(&covered.to_ne_bytes());
        let _ = server.write_all(&event);
    }
}

fn spawn_layer_probe_stub(
    layer_size: (u32, u32),
    behind_light: u32,
) -> (std::os::unix::net::UnixStream, std::thread::JoinHandle<()>) {
    spawn_layer_probe_stub_with_cover(layer_size, behind_light, None)
}

fn spawn_layer_probe_stub_with_cover(
    layer_size: (u32, u32),
    behind_light: u32,
    covered_cmd: Option<std::sync::Arc<std::sync::atomic::AtomicU8>>,
) -> (std::os::unix::net::UnixStream, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};

    let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut reg_id = None;
        let mut canvas_mgr_id = None;
        let mut layer_shell_id = None;
        let mut canvases = Vec::new();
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
                let mut send_global = |name: u32, iface: &str, version: u32| {
                    let str_len = iface.len() + 1;
                    let padded = (str_len + 3) & !3;
                    let msg_size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
                    let mut msg = Vec::with_capacity(msg_size as usize);
                    msg.extend_from_slice(&reg.to_ne_bytes());
                    msg.extend_from_slice(&(msg_size << 16).to_ne_bytes());
                    msg.extend_from_slice(&name.to_ne_bytes());
                    msg.extend_from_slice(&u32::try_from(str_len).expect("str len").to_ne_bytes());
                    msg.extend_from_slice(iface.as_bytes());
                    msg.resize(msg.len() + (padded - iface.len()), 0);
                    msg.extend_from_slice(&version.to_ne_bytes());
                    let _ = server.write_all(&msg);
                };
                send_global(1, "wl_compositor", 4);
                send_global(
                    2,
                    "meridian_canvas_manager_v1",
                    meridian_canvas::WIRE_PROTOCOL_VERSION,
                );
                send_global(3, "zwlr_layer_shell_v1", 4);
                send_global(4, "xdg_wm_base", 3);
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                write_covered_events(&mut server, &canvases, covered_cmd.as_deref());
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
                let new_id = u32::from_ne_bytes([
                    payload[tail],
                    payload[tail + 1],
                    payload[tail + 2],
                    payload[tail + 3],
                ]);
                if name == 2 {
                    canvas_mgr_id = Some(new_id);
                } else if name == 3 {
                    layer_shell_id = Some(new_id);
                }
            } else if Some(object) == canvas_mgr_id && opcode == 1 && payload.len() >= 4 {
                canvases.push(u32::from_ne_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
            } else if Some(object) == layer_shell_id && opcode == 0 && payload.len() >= 4 {
                let layer_id = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let mut configure = Vec::with_capacity(20);
                configure.extend_from_slice(&layer_id.to_ne_bytes());
                configure.extend_from_slice(&(20_u32 << 16).to_ne_bytes());
                configure.extend_from_slice(&1_u32.to_ne_bytes());
                configure.extend_from_slice(&layer_size.0.to_ne_bytes());
                configure.extend_from_slice(&layer_size.1.to_ne_bytes());
                let _ = server.write_all(&configure);
            } else if canvases.contains(&object) && opcode == 4 && payload.len() >= 16 {
                let width = i32::from_ne_bytes([payload[8], payload[9], payload[10], payload[11]]);
                let height =
                    i32::from_ne_bytes([payload[12], payload[13], payload[14], payload[15]]);
                if width > 0 && height > 0 {
                    let mut behind = Vec::with_capacity(12);
                    behind.extend_from_slice(&object.to_ne_bytes());
                    behind.extend_from_slice(&((12_u32 << 16) | 3).to_ne_bytes());
                    behind.extend_from_slice(&behind_light.to_ne_bytes());
                    let _ = server.write_all(&behind);
                }
            }
        }
    });
    (client, thread)
}

fn make_test_layer_shown(
    name: &'static str,
    options: crate::surface::LayerOptions,
    layer: crate::surface::LayerSurface,
    view: View<()>,
) -> crate::app::Shown<()> {
    use crate::{
        app::{Shell, Shown, SurfaceRuns},
        view::Key,
    };

    Shown {
        key: Key::of(name),
        surface: Shell::Layer {
            options: options.clone(),
            sent: options,
            surface: layer,
        },
        root: Node::new(view),
        gone: Vec::new(),
        drawn: Drawn::default(),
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
        glass_polarity: BackdropPolarity::new(),
        glass_gauged: None,
        glass_snap: false,
        glass_probe: GlassProbe::Idle,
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
        runs: SurfaceRuns::default(),
        drawn_once: false,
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

#[test]
fn intra_canvas_scrim_folds_into_pre_show_probe_polarity() {
    use crate::surface::{LayerOptions, LayerSurface};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_layer_probe_stub((1000, 800), 220);
    let display = Display::from_socket(client).expect("display");
    let light_style = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    });
    let options = LayerOptions::new();
    let layer = LayerSurface::new(&display, &options);
    display.roundtrip();

    let card = empty()
        .min_size(300.0, 200.0)
        .adaptive_bar()
        .align(Align::Center, Align::Center);
    let mut scrim_view: View<()> = overlay![card].background([0.0, 0.0, 0.0, 0.45]).into();
    scrim_view.in_style(&light_style);
    let mut shown = make_test_layer_shown("scrim-probe", options, layer, scrim_view);

    let mut typesetter = Typesetter::default();
    let t0 = Instant::now();
    shown.draw(&display, &mut typesetter, &light_style, &light_style, t0);
    assert!(shown.glass_probe.is_pending());
    assert!(shown.drawn.root.is_none());

    // Raw desktop behind the empty probe root is bright (220), which alone
    // keeps dark ink; through the 0.45 black intra-canvas scrim (220 * 0.55 =
    // 121 < 138), frame 1 must resolve to white ink without a delayed flip.
    display.roundtrip();
    let (redescribe, _) =
        super::poll_shown_glass(&mut shown, &light_style, t0 + Duration::from_millis(16));
    assert!(redescribe);
    assert!(
        !shown
            .glass_polarity
            .style_for(&light_style)
            .glass_dark_ink(),
        "0.45 black intra-canvas scrim over light=220 backdrop must probe as dark glass (white ink)"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn probe_timeout_marks_revealed_so_late_reading_crossfades_without_snap() {
    use crate::surface::{LayerOptions, LayerSurface};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_layer_probe_stub((800, 600), 240);
    let display = Display::from_socket(client).expect("display");
    let dark_style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let options = LayerOptions::new();
    let layer = LayerSurface::new(&display, &options);
    display.roundtrip();

    let card = empty()
        .min_size(240.0, 120.0)
        .adaptive_bar()
        .align(Align::Center, Align::Center);
    let mut view: View<()> = overlay![card].into();
    view.in_style(&dark_style);
    let mut shown = make_test_layer_shown("timeout-crossfade", options, layer, view);

    let mut typesetter = Typesetter::default();
    let t0 = Instant::now();
    // First draw starts the probe; do not roundtrip yet so no behind arrives.
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t0);
    assert!(shown.glass_probe.is_pending());

    // Probe times out and reveals the surface in default dark polarity.
    shown.draw(
        &display,
        &mut typesetter,
        &dark_style,
        &dark_style,
        t0 + PROBE_TIMEOUT,
    );
    assert_eq!(shown.glass_probe, GlassProbe::Done);
    assert!(shown.drawn.root.is_some());

    // Now the late behind(240) arrives: because the surface already revealed,
    // polarity must transition via smooth crossfade (glass_snap == false).
    display.roundtrip();
    let (redescribe, _) = super::poll_shown_glass(
        &mut shown,
        &dark_style,
        t0 + PROBE_TIMEOUT + Duration::from_millis(8),
    );
    assert!(redescribe);
    assert!(shown.glass_polarity.style_for(&dark_style).glass_dark_ink());
    assert!(
        !shown.glass_snap,
        "post-timeout behind reading must crossfade smoothly instead of hard-snapping"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn mapped_layer_keeps_glass_probe_done_and_polarity_across_covered_toggle() {
    use std::sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    };

    use crate::{
        app::Shell,
        surface::{LayerOptions, LayerSurface},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let covered_cmd = Arc::new(AtomicU8::new(0));
    let (client, server) =
        spawn_layer_probe_stub_with_cover((1000, 800), 220, Some(Arc::clone(&covered_cmd)));
    let display = Display::from_socket(client).expect("display");
    let dark_style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let options = LayerOptions::new();
    let layer = LayerSurface::new(&display, &options);
    display.roundtrip();

    let bar = empty()
        .min_size(300.0, 40.0)
        .adaptive_bar()
        .align(Align::Center, Align::Start);
    let mut view: View<()> = overlay![bar].into();
    view.in_style(&dark_style);
    let mut shown = make_test_layer_shown("mapped-bar", options, layer, view);

    let mut typesetter = Typesetter::default();
    let t0 = Instant::now();
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t0);
    assert!(shown.glass_probe.is_pending());

    display.roundtrip();
    let t1 = t0 + Duration::from_millis(16);
    let _ = super::poll_shown_glass(&mut shown, &dark_style, t1);
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t1);
    assert_eq!(shown.glass_probe, GlassProbe::Done);
    let root_before = shown.drawn.root.expect("mapped layer root");
    let measured_before = shown.glass_polarity.measured();
    assert!(measured_before.is_some());

    covered_cmd.store(1, Ordering::Release);
    display.roundtrip();
    let is_covered = matches!(&shown.surface, Shell::Layer { surface, .. } if surface.covered());
    assert!(is_covered, "layer must observe covered(true)");

    let t2 = t1 + Duration::from_millis(16);
    assert_eq!(
        super::poll_shown_glass(&mut shown, &dark_style, t2),
        (false, None)
    );
    super::sync_shown_glass_gauge(&mut shown, &dark_style);
    assert!(
        shown.glass_gauged.is_none(),
        "covered mapped layer must pause compositor backdrop gauge"
    );
    assert_eq!(
        shown.glass_probe,
        GlassProbe::Done,
        "covered mapped layer must keep GlassProbe::Done"
    );
    assert_eq!(
        shown.glass_polarity.measured(),
        measured_before,
        "covered mapped layer must keep measured polarity across poll and gauge sync"
    );

    covered_cmd.store(2, Ordering::Release);
    display.roundtrip();
    let t3 = t2 + Duration::from_millis(16);
    let _ = super::poll_shown_glass(&mut shown, &dark_style, t3);
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t3);
    super::sync_shown_glass_gauge(&mut shown, &dark_style);
    assert_eq!(
        shown.glass_probe,
        GlassProbe::Done,
        "uncovered mapped layer must not re-probe with an empty root"
    );
    assert_eq!(shown.drawn.root, Some(root_before));
    assert!(
        shown.glass_gauged.is_some(),
        "uncovered mapped layer must re-arm its backdrop gauge"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn unrevealed_or_hidden_layer_still_resets_glass_probe_when_inactive() {
    use std::sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    };

    use crate::surface::{LayerOptions, LayerSurface};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let covered_cmd = Arc::new(AtomicU8::new(0));
    let (client, server) =
        spawn_layer_probe_stub_with_cover((1000, 800), 220, Some(Arc::clone(&covered_cmd)));
    let display = Display::from_socket(client).expect("display");
    let dark_style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let options = LayerOptions::new();
    let layer = LayerSurface::new(&display, &options);
    display.roundtrip();

    let bar = empty()
        .min_size(300.0, 40.0)
        .adaptive_bar()
        .align(Align::Center, Align::Start);
    let mut view: View<()> = overlay![bar].into();
    view.in_style(&dark_style);
    let mut shown = make_test_layer_shown("unrevealed-bar", options, layer, view);

    let mut typesetter = Typesetter::default();
    let t0 = Instant::now();
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t0);
    assert!(shown.glass_probe.is_pending());
    assert!(shown.drawn.root.is_none());

    covered_cmd.store(1, Ordering::Release);
    display.roundtrip();
    let t1 = t0 + Duration::from_millis(16);
    assert_eq!(
        super::poll_shown_glass(&mut shown, &dark_style, t1),
        (false, None)
    );
    assert!(
        shown.glass_probe.is_ready(),
        "covered unrevealed layer must abort Pending probe into Ready so the empty probe node is retired"
    );
    assert!(shown.glass_polarity.measured().is_none());

    covered_cmd.store(2, Ordering::Release);
    display.roundtrip();
    let t2 = t1 + Duration::from_millis(16);
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t2);
    display.roundtrip();
    let t3 = t2 + Duration::from_millis(16);
    let _ = super::poll_shown_glass(&mut shown, &dark_style, t3);
    shown.draw(&display, &mut typesetter, &dark_style, &dark_style, t3);
    assert_eq!(shown.glass_probe, GlassProbe::Done);
    assert!(shown.drawn.root.is_some());

    shown.hidden = true;
    let t4 = t3 + Duration::from_millis(16);
    assert_eq!(
        super::poll_shown_glass(&mut shown, &dark_style, t4),
        (false, None)
    );
    super::sync_shown_glass_gauge(&mut shown, &dark_style);
    assert_eq!(shown.glass_probe, GlassProbe::Idle);
    assert!(shown.glass_polarity.measured().is_none());
    assert!(shown.glass_gauged.is_none());

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn adaptive_layer_reseeds_midtone_polarity_on_scheme_switch_without_new_reading() {
    use crate::surface::{LayerOptions, LayerSurface};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, server) = spawn_layer_probe_stub((1000, 36), 146);
    let display = Display::from_socket(client).expect("display");
    let light_style = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    });
    let dark_style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let options = LayerOptions::new();
    let layer = LayerSurface::new(&display, &options);
    display.roundtrip();

    let bar = empty()
        .min_size(1000.0, 36.0)
        .adaptive_bar()
        .align(Align::Start, Align::Start);
    let mut view: View<()> = overlay![bar].into();
    view.in_style(&light_style);
    let mut shown = make_test_layer_shown("floating-bar", options, layer, view);

    let mut typesetter = Typesetter::default();
    let t0 = Instant::now();
    shown.draw(&display, &mut typesetter, &light_style, &light_style, t0);
    display.roundtrip();
    let t1 = t0 + Duration::from_millis(16);
    let _ = super::poll_shown_glass(&mut shown, &light_style, t1);
    shown.draw(&display, &mut typesetter, &light_style, &light_style, t1);
    assert!(
        shown
            .glass_polarity
            .style_for(&light_style)
            .glass_dark_ink()
    );

    // Switch Light -> Dark with no new compositor behind reading: mid-tone 146
    // must re-seed to light ink for dark glass instead of staying dark ink.
    let t2 = t1 + Duration::from_millis(16);
    let (redescribe, wake) = super::poll_shown_glass(&mut shown, &dark_style, t2);
    assert!(redescribe);
    assert_eq!(wake, None);
    assert!(
        !shown.glass_polarity.style_for(&dark_style).glass_dark_ink(),
        "floating adaptive bar switching Light -> Dark over mid-tone backdrop must use light ink"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn floating_edge_bar_islands_merge_into_stable_strip_gauge() {
    use crate::{Insets, view::Glass};

    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let island = |left: f32, top: f32, width: f32, height: f32| {
        empty()
            .min_size(width, height)
            .glass(Glass::for_adaptive_bar(&style))
            .align(Align::Start, Align::Start)
            .margin(Insets {
                top,
                right: 0.0,
                bottom: 0.0,
                left,
            })
    };

    // Horizontal floating top bar: Start, Center, and End glass islands merge
    // into one horizontal edge strip that stays fixed when one island grows.
    let initial = layout(
        overlay![
            island(4.0, 4.0, 180.0, 32.0),
            island(610.0, 4.0, 220.0, 32.0),
            island(1176.0, 4.0, 260.0, 32.0),
        ]
        .into(),
        &style,
        (1440, 50),
    );
    let widened_start = layout(
        overlay![
            island(4.0, 4.0, 340.0, 32.0),
            island(610.0, 4.0, 220.0, 32.0),
            island(1176.0, 4.0, 260.0, 32.0),
        ]
        .into(),
        &style,
        (1440, 50),
    );
    assert_eq!(
        active_glass_bounds(&initial, (1440, 50)),
        Some((4.0, 4.0, 1432.0, 32.0)),
        "horizontal floating edge bar islands must share one strip gauge"
    );
    assert_eq!(
        active_glass_bounds(&widened_start, (1440, 50)),
        Some((4.0, 4.0, 1432.0, 32.0)),
        "growing one floating island must not jump the strip gauge rect"
    );

    // Vertical floating dock strip merges islands along the vertical band.
    let vertical_dock = layout(
        overlay![
            island(16.0, 12.0, 48.0, 180.0),
            island(16.0, 768.0, 48.0, 120.0),
        ]
        .into(),
        &style,
        (80, 900),
    );
    assert_eq!(
        active_glass_bounds(&vertical_dock, (80, 900)),
        Some((16.0, 12.0, 48.0, 876.0)),
        "vertical floating edge dock islands must share one vertical strip gauge"
    );
}

fn write_stub_globals(server: &mut std::os::unix::net::UnixStream, reg: u32) {
    use std::io::Write;
    let globals = [
        (1_u32, "wl_compositor", 4_u32),
        (
            2,
            "meridian_canvas_manager_v1",
            meridian_canvas::WIRE_PROTOCOL_VERSION,
        ),
        (3, "zwlr_layer_shell_v1", 4),
        (4, "xdg_wm_base", 3),
    ];
    for (name, iface, version) in globals {
        let str_len = iface.len() + 1;
        let padded = (str_len + 3) & !3;
        let msg_size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
        let mut msg = Vec::with_capacity(msg_size as usize);
        msg.extend_from_slice(&reg.to_ne_bytes());
        msg.extend_from_slice(&(msg_size << 16).to_ne_bytes());
        msg.extend_from_slice(&name.to_ne_bytes());
        msg.extend_from_slice(&u32::try_from(str_len).expect("str len").to_ne_bytes());
        msg.extend_from_slice(iface.as_bytes());
        msg.resize(msg.len() + (padded - iface.len()), 0);
        msg.extend_from_slice(&version.to_ne_bytes());
        let _ = server.write_all(&msg);
    }
}

fn write_callback_done(server: &mut std::os::unix::net::UnixStream, cb: u32) {
    use std::io::Write;
    let mut reply = Vec::with_capacity(24);
    reply.extend_from_slice(&cb.to_ne_bytes());
    reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
    reply.extend_from_slice(&0_u32.to_ne_bytes());
    reply.extend_from_slice(&1_u32.to_ne_bytes());
    reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
    reply.extend_from_slice(&cb.to_ne_bytes());
    let _ = server.write_all(&reply);
}

#[expect(
    clippy::type_complexity,
    reason = "test stub returns socket, recorded gauge rects, and join handle"
)]
fn spawn_recording_layer_stub(
    layer_size: (u32, u32),
    behind_light: u32,
    withhold_frame: bool,
) -> (
    std::os::unix::net::UnixStream,
    Arc<Mutex<Vec<(i32, i32, i32, i32)>>>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};

    let gauges = Arc::new(Mutex::new(Vec::new()));
    let gauges_server = Arc::clone(&gauges);
    let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let (mut reg_id, mut comp_id, mut mgr_id, mut shell_id) = (None, None, None, None);
        let (mut surfaces, mut canvases) = (Vec::new(), Vec::new());
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
            let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
            let (size, opcode) = ((word >> 16) as usize, word & 0xFFFF);
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            let u32_at =
                |at: usize| u32::from_ne_bytes(payload[at..at + 4].try_into().expect("u32"));
            let i32_at =
                |at: usize| i32::from_ne_bytes(payload[at..at + 4].try_into().expect("i32"));
            if object == 1 && opcode == 1 && payload.len() >= 4 {
                let reg = u32_at(0);
                reg_id = Some(reg);
                write_stub_globals(&mut server, reg);
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                write_callback_done(&mut server, u32_at(0));
            } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
                let new_id = u32_at(payload.len() - 4);
                match u32_at(0) {
                    1 => comp_id = Some(new_id),
                    2 => mgr_id = Some(new_id),
                    3 => shell_id = Some(new_id),
                    _ => {}
                }
            } else if Some(object) == comp_id && opcode == 0 && payload.len() >= 4 {
                surfaces.push(u32_at(0));
            } else if surfaces.contains(&object)
                && opcode == 3
                && payload.len() >= 4
                && !withhold_frame
            {
                write_callback_done(&mut server, u32_at(0));
            } else if Some(object) == mgr_id && opcode == 1 && payload.len() >= 4 {
                canvases.push(u32_at(0));
            } else if Some(object) == shell_id && opcode == 0 && payload.len() >= 4 {
                let mut configure = Vec::with_capacity(20);
                configure.extend_from_slice(&u32_at(0).to_ne_bytes());
                configure.extend_from_slice(&(20_u32 << 16).to_ne_bytes());
                configure.extend_from_slice(&1_u32.to_ne_bytes());
                configure.extend_from_slice(&layer_size.0.to_ne_bytes());
                configure.extend_from_slice(&layer_size.1.to_ne_bytes());
                let _ = server.write_all(&configure);
            } else if canvases.contains(&object) && opcode == 4 && payload.len() >= 16 {
                let rect = (
                    i32_at(0) >> 8,
                    i32_at(4) >> 8,
                    i32_at(8) >> 8,
                    i32_at(12) >> 8,
                );
                gauges_server.lock().expect("gauges").push(rect);
                if rect.2 > 0 && rect.3 > 0 {
                    let mut behind = Vec::with_capacity(12);
                    behind.extend_from_slice(&object.to_ne_bytes());
                    behind.extend_from_slice(&((12_u32 << 16) | 3).to_ne_bytes());
                    behind.extend_from_slice(&behind_light.to_ne_bytes());
                    let _ = server.write_all(&behind);
                }
            }
        }
    });
    (client, gauges, thread)
}

#[test]
fn switching_from_plateless_on_behind_to_adaptive_glass_preserves_gauge() {
    use crate::{
        Insets,
        surface::{LayerOptions, LayerSurface},
        view::Glass,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, gauges, server) = spawn_recording_layer_stub((1000, 40), 220, false);
    let display = Display::from_socket(client).expect("display");
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let options = LayerOptions::new();
    let layer = LayerSurface::new(&display, &options);
    display.roundtrip();

    // Start in plateless Transparent mode with `on_behind` active.
    let mut plateless: View<()> = empty().min_size(1000.0, 40.0);
    plateless.in_style(&style);
    let mut shown = make_test_layer_shown("bar-style-switch", options, layer, plateless);
    shown.told_behind = Some(std::rc::Rc::new(|_| ()));
    let mut typesetter = Typesetter::default();
    let t0 = Instant::now();
    shown.draw(&display, &mut typesetter, &style, &style, t0);
    super::sync_shown_glass_gauge(&mut shown, &style);
    let _ = shown.measured_told();
    display.roundtrip();
    assert_eq!(
        gauges.lock().expect("gauges").as_slice(),
        &[(0, 0, 1000, 40)]
    );

    // Switch to an adaptive glass FloatingBar (`told_behind = None`).
    let mut glass_view: View<()> = overlay![
        empty()
            .min_size(980.0, 32.0)
            .glass(Glass::for_adaptive_bar(&style))
            .align(Align::Start, Align::Start)
            .margin(Insets {
                top: 4.0,
                right: 0.0,
                bottom: 0.0,
                left: 10.0,
            })
    ]
    .into();
    glass_view.in_style(&style);
    shown.told_behind = None;
    shown.root = Node::new(glass_view);
    shown.glass_probe = GlassProbe::Done;

    let t1 = t0 + Duration::from_millis(16);
    shown.draw(&display, &mut typesetter, &style, &style, t1);
    super::sync_shown_glass_gauge(&mut shown, &style);
    let _ = shown.measured_told();
    display.roundtrip();
    assert_eq!(
        gauges.lock().expect("gauges").as_slice(),
        &[(0, 0, 1000, 40), (10, 4, 980, 32)],
        "leaving on_behind for adaptive glass must not send a zero gauge wipeout"
    );

    // Switching to plain opaque chrome with neither on_behind nor adaptive glass
    // clears the compositor gauge cleanly.
    let mut opaque_view: View<()> = empty().min_size(1000.0, 40.0);
    opaque_view.in_style(&style);
    shown.root = Node::new(opaque_view);
    let t2 = t1 + Duration::from_millis(16);
    shown.draw(&display, &mut typesetter, &style, &style, t2);
    super::sync_shown_glass_gauge(&mut shown, &style);
    let _ = shown.measured_told();
    display.roundtrip();
    assert_eq!(
        gauges.lock().expect("gauges").last().copied(),
        Some((0, 0, 0, 0)),
        "clearing both on_behind and adaptive glass must cancel the compositor gauge"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn on_behind_polls_in_phase_one_while_awaiting_frame_callback() {
    use std::cell::Cell;

    use crate::{
        Context,
        meridian::LayerEvents,
        surface::{Anchor, Component, Layer, LayerOptions, Running, Surface, layer},
    };

    struct BehindWatcher {
        readings: std::rc::Rc<Cell<usize>>,
        last: std::rc::Rc<Cell<Option<f32>>>,
    }

    impl Component for BehindWatcher {
        type Message = f32;

        fn update(&mut self, light: f32) {
            self.readings.set(self.readings.get() + 1);
            self.last.set(Some(light));
        }

        fn view(&self, _: &Context) -> Vec<Surface<f32>> {
            vec![
                layer(
                    "watcher",
                    LayerOptions::new()
                        .layer(Layer::Top)
                        .anchor(Anchor::Top | Anchor::Left)
                        .size(400, 40),
                    empty().min_size(400.0, 40.0),
                )
                .on_behind(|light| light),
            ]
        }
    }

    let mut looper = meridian_loop::Loop::new().expect("loop");
    let (client, gauges, server) = spawn_recording_layer_stub((400, 40), 220, true);
    let display = Display::from_socket(client).expect("display");
    let readings = std::rc::Rc::new(Cell::new(0));
    let last = std::rc::Rc::new(Cell::new(None));
    let app = Running::new(&display, |_| BehindWatcher {
        readings: std::rc::Rc::clone(&readings),
        last: std::rc::Rc::clone(&last),
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    while readings.get() == 0 && Instant::now() < deadline {
        display.roundtrip();
        let _ = looper.turn(Some(Duration::from_millis(5)));
    }
    assert!(
        !gauges.lock().expect("gauges").is_empty(),
        "layer with on_behind must arm its compositor gauge"
    );
    assert!(
        readings.get() >= 1,
        "on_behind must deliver readings in Phase 1 even while wl_surface::frame is withheld"
    );
    assert!(
        last.get().is_some_and(|v| (v - 220.0 / 255.0).abs() < 0.01),
        "expected behind reading ~220/255, got {:?}",
        last.get()
    );

    drop(app);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn active_glass_bounds_skips_overlay_siblings_behind_active_modal() {
    use crate::{Insets, WidgetInput, lightbox, navigation};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let app_light = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    // Active modal dark-scrim Lightbox over an adaptive pane suppresses gauging.
    let buried_page = empty()
        .min_size(300.0, 44.0)
        .adaptive_bar()
        .align(Align::Center, Align::Start);
    let modal_lb: View<()> = lightbox(empty().expand(), ())
        .bottom(navigation::pill(crate::label("Controls"), Insets::x(12.0)))
        .into();
    let root = layout(
        overlay![buried_page, modal_lb].into(),
        &app_light,
        (800, 600),
    );
    assert_eq!(active_glass_bounds(&root, (800, 600)), None);

    // Hidden modal (opacity 0.0) does not occlude earlier adaptive Overlay siblings.
    let buried_page = empty()
        .min_size(300.0, 44.0)
        .adaptive_bar()
        .align(Align::Center, Align::Start);
    let hidden_modal = empty().expand().modal().opacity(0.0);
    let root = layout(
        overlay![buried_page, hidden_modal].into(),
        &app_light,
        (800, 600),
    );
    assert_eq!(
        active_glass_bounds(&root, (800, 600)),
        Some((250.0, 0.0, 300.0, 44.0))
    );

    // Active modal with its own adaptive pane gauges strictly the modal pane.
    let buried_wide = empty()
        .min_size(500.0, 44.0)
        .adaptive_bar()
        .align(Align::Center, Align::Start);
    let front_modal = overlay![
        empty()
            .min_size(160.0, 40.0)
            .adaptive_bar()
            .align(Align::Center, Align::End)
    ]
    .expand()
    .modal();
    let root = layout(
        overlay![buried_wide, front_modal].into(),
        &app_light,
        (800, 600),
    );
    assert_eq!(
        active_glass_bounds(&root, (800, 600)),
        Some((320.0, 560.0, 160.0, 40.0))
    );
}

#[test]
fn active_glass_bounds_excludes_standard_app_windows_and_locked_scopes() {
    use std::rc::Rc;

    use crate::{
        About, Body, Page,
        app_window::{AppWindow, AppWindowMessage},
        surface::WindowOptions,
        view::Key,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let app_light = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    let noop: Rc<dyn Fn(AppWindowMessage)> = Rc::new(|_| {});
    let win = AppWindow::on_run(None, About::default(), &noop);
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        Body::sidebar(
            crate::column![crate::list_row("All")],
            Page::scrolled(empty().min_size(0.0, 1000.0))
                .title("Notes")
                .action(crate::button("Add")),
        ),
        noop,
        Rc::new(|| {}),
        1.0,
    );
    let root = layout(surface.into_root(), &app_light, (900, 640));
    assert_eq!(active_glass_bounds(&root, (900, 640)), None);

    for scope in [
        crate::view::GlassScope::Scheme,
        crate::view::GlassScope::Light,
        crate::view::GlassScope::Dark,
    ] {
        let mut locked: View<()> = overlay![
            empty()
                .min_size(200.0, 40.0)
                .adaptive_bar()
                .align(Align::Center, Align::Center)
        ]
        .into();
        locked.look_mut().glass_scope = Some(scope);
        let root = layout(locked, &app_light, (800, 600));
        assert_eq!(
            active_glass_bounds(&root, (800, 600)),
            None,
            "polarity-locked {scope:?} subtree must never arm a backdrop gauge"
        );
    }
}

#[test]
fn nested_glass_scopes_propagate_and_override_without_losing_surface_polarity() {
    use crate::{WidgetLook, column, paint};

    let dark_shell = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    // Flipped surface style (dark shell over bright backdrop -> light ink polarity).
    let flipped_surface = dark_shell.for_glass_polarity(true);
    let scheme_accent = dark_shell.glass_accent().color;
    let flipped_accent = flipped_surface.glass_accent().color;
    assert_ne!(scheme_accent, flipped_accent);

    // Build a Tier::Card (GlassScope::Scheme) containing:
    // 1. A nested descendant inheriting GlassScope::Scheme without setting its own scope.
    // 2. A nested descendant explicitly switching back to GlassScope::Adaptive.
    // 3. A nested Tier::Menu card inside a Scroll container.
    let inherited_leaf: View<()> = empty().background(paint::ACCENT_TEXT);
    let mut adaptive_leaf: View<()> = empty().background(paint::ACCENT_TEXT);
    adaptive_leaf.look_mut().glass_scope = Some(crate::view::GlassScope::Adaptive);
    let nested_menu: View<()> = column![empty().background(paint::ACCENT_TEXT)]
        .part(Tier::Menu)
        .into();
    let card: View<()> = column![
        column![inherited_leaf],
        adaptive_leaf,
        crate::scroll(crate::Axis::Down, nested_menu),
    ]
    .part(Tier::Card)
    .into();

    let root = layout(card, &flipped_surface, (400, 300));
    let inherited_node = &root.children[0].children[0];
    assert_eq!(
        inherited_node.look.fill,
        Some(crate::view::Fill::Paint(crate::view::Paint::Color(
            scheme_accent
        ))),
        "descendants inside Tier::Card must inherit Scheme-anchored glass polarity"
    );

    let adaptive_node = &root.children[1];
    assert_eq!(
        adaptive_node.look.fill,
        Some(crate::view::Fill::Paint(crate::view::Paint::Color(
            flipped_accent
        ))),
        "explicit GlassScope::Adaptive inside Tier::Card must recover surface polarity"
    );

    let scrolled_menu_leaf = &root.children[2].children[0].children[0];
    assert_eq!(
        scrolled_menu_leaf.look.fill,
        Some(crate::view::Fill::Paint(crate::view::Paint::Color(
            scheme_accent
        ))),
        "nested Tier::Menu inside Scroll must retain Scheme-anchored glass polarity"
    );
}
