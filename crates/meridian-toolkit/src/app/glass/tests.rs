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
    // Full-screen transparent overlay holding a centered 300x200 glass card.
    let card = empty()
        .min_size(300.0, 200.0)
        .part(Tier::Card)
        .align(Align::Center, Align::Center);
    let full: View<()> = overlay![card].into();
    let root = layout(full, &style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((350.0, 300.0, 300.0, 200.0))
    );

    // Hidden (zero-opacity) glass card produces no gauge rect.
    let invisible = empty()
        .min_size(300.0, 200.0)
        .part(Tier::Card)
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
        .part(Tier::Card)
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
    let floating_pill = empty()
        .min_size(180.0, 44.0)
        .glass(Glass::for_tier(&app_style, Tier::Bar))
        .align(Align::Center, Align::Center);

    // Non-adaptive panes alone produce no gauge rect.
    let non_adaptive: View<()> = overlay![sidebar, header, toned, lens].into();
    let root = layout(non_adaptive, &app_style, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);

    // Adding an adaptive floating pill gauges strictly that pill's rect.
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
        .part(Tier::Card)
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
        .part(Tier::Card)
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
        .glass(crate::view::Glass::for_tier(&style, Tier::Bar))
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
